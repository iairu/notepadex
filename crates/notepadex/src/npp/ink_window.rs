//! The window plugins paint on ([`super::ink`]), where the plugin runs.
//!
//! Windows drops what is painted on a window that is not shown. So the
//! Scintilla windows are shown while a plugin paints, in a layered window
//! that is wholly see-through: Windows keeps the picture of such a window in
//! memory, from where it is read, and passes the mouse on to what is below.
//!
//! * In the process of a plugin that window is what the plugin takes for
//!   Notepad++. It stays shown while the plugin paints something.
//! * Inside NotepadEX it is the Scintilla window itself, which lies over the
//!   editor, and only while the plugins paint: nothing else of NotepadEX
//!   runs meanwhile.
//!
//! A plugin that has painted nothing for a while gets such a window only now
//! and then, and one that cannot paint ([`ink::may_paint`]) never.

use super::ink::{self, Canvas, Sent};
use super::own_window;
use super::win::sci_subclassed;
use super::wire::Writer;
use std::cell::{Cell, RefCell};
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::{HWND, RECT};
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

/// How often it is tried whether a plugin paints now that did not before.
const TRY: Duration = Duration::from_secs(2);
/// After how many times without anything it counts as one that does not.
const QUIET: u32 = 60;

/// The windows plugins paint on.
#[derive(Clone, Copy)]
pub struct Windows {
    pub sci: [HWND; 2],
    /// The window they are in, if that is the see-through one.
    pub apart: Option<HWND>,
}

#[derive(Default)]
struct State {
    /// Plugins here paint something, as far as is known.
    awake: bool,
    /// How often in a row they did not.
    quiet: u32,
    /// When that was last looked at.
    tried: Option<Instant>,
    /// There is a window to paint on now.
    shown: bool,
    views: [Option<Canvas>; 2],
    sent: [Sent; 2],
    pictures: [Option<Picture>; 2],
}

thread_local! {
    static STATE: RefCell<State> = RefCell::new(State::default());
    /// A plugin of this process may paint.
    static MAY: Cell<bool> = const { Cell::new(false) };
    /// What the two windows are filled with, 0xBBGGRR.
    static KEYS: Cell<[u32; 2]> = const { Cell::new([0; 2]) };
    /// The windows are shown, or hidden, by this module.
    static SHOWING: Cell<bool> = const { Cell::new(false) };
}

fn state<R>(f: impl FnOnce(&mut State) -> R) -> R {
    STATE.with(|s| f(&mut s.borrow_mut()))
}

/// A plugin that may paint was loaded here.
pub fn expect() {
    MAY.with(|m| m.set(true));
}

/// The plugin did something: it may paint now.
pub fn try_again() {
    state(|s| s.tried = None);
}

/// NotepadEX did not get what was sent: all of it is sent again.
pub fn send_anew() {
    state(|s| s.sent = Default::default());
}

pub fn is_awake() -> bool {
    state(|s| s.awake)
}

/// Whether the windows may be shown now: only by this module.
pub fn is_showing() -> bool {
    SHOWING.with(|s| s.get())
}

/// Where the picture of a window is copied to.
struct Picture {
    size: [i32; 2],
    dc: HDC,
    bitmap: HBITMAP,
    old: HGDIOBJ,
    bits: *const u32,
}

impl Picture {
    fn new(size: [i32; 2]) -> Option<Picture> {
        // SAFETY: a bitmap of the size asked for, which Windows makes; it is
        // given back when anything fails.
        unsafe {
            let dc = CreateCompatibleDC(std::ptr::null_mut());
            if dc.is_null() {
                return None;
            }
            let mut info: BITMAPINFO = std::mem::zeroed();
            info.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
            info.bmiHeader.biWidth = size[0];
            // the first row on top
            info.bmiHeader.biHeight = -size[1];
            info.bmiHeader.biPlanes = 1;
            info.bmiHeader.biBitCount = 32;
            info.bmiHeader.biCompression = BI_RGB;
            let mut bits = std::ptr::null_mut();
            let none = std::ptr::null_mut();
            let bitmap = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &raw mut bits, none, 0);
            if bitmap.is_null() || bits.is_null() {
                DeleteDC(dc);
                return None;
            }
            let old = SelectObject(dc, bitmap);
            Some(Picture {
                size,
                dc,
                bitmap,
                old,
                bits: bits as *const u32,
            })
        }
    }

    /// Copies what is on `hwnd`.
    fn copy(&mut self, hwnd: HWND) -> Option<&[u32]> {
        let [w, h] = self.size;
        // SAFETY: the bitmap has w * h pixels of four bytes, and Windows is
        // done with it after GdiFlush.
        unsafe {
            let from = GetDC(hwnd);
            if from.is_null() {
                return None;
            }
            let ok = BitBlt(self.dc, 0, 0, w, h, from, 0, 0, SRCCOPY);
            ReleaseDC(hwnd, from);
            GdiFlush();
            (ok != 0).then(|| std::slice::from_raw_parts(self.bits, w as usize * h as usize))
        }
    }
}

impl Drop for Picture {
    fn drop(&mut self) {
        // SAFETY: made in `new`.
        unsafe {
            SelectObject(self.dc, self.old);
            DeleteObject(self.bitmap);
            DeleteDC(self.dc);
        }
    }
}

/// Fills `hwnd` with the colour plugins paint on.
unsafe fn fill(hwnd: HWND, dc: HDC) {
    let view = own_window::view_of(hwnd).unwrap_or(0).min(1);
    let mut all: RECT = std::mem::zeroed();
    GetClientRect(hwnd, &raw mut all);
    SetBkColor(dc, KEYS.with(|k| k.get())[view]);
    let none = std::ptr::null();
    ExtTextOutW(dc, 0, 0, ETO_OPAQUE, &raw const all, none, 0, none.cast());
}

/// `WM_PAINT` of a Scintilla window: a plugin that is asked before it
/// paints on what this leaves.
///
/// # Safety
/// `hwnd` is a Scintilla window of this thread, which has that message.
pub unsafe fn paint(hwnd: HWND) {
    let mut ps: PAINTSTRUCT = std::mem::zeroed();
    let dc = BeginPaint(hwnd, &raw mut ps);
    if !dc.is_null() {
        fill(hwnd, dc);
    }
    EndPaint(hwnd, &raw const ps);
}

/// Makes `hwnd` see-through, for the eye and for the mouse. False when
/// Windows cannot do that.
unsafe fn see_through(hwnd: HWND) -> bool {
    let style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
    let more = (WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE) as isize;
    SetWindowLongPtrW(hwnd, GWL_EXSTYLE, style | more);
    let now = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
    if now & WS_EX_LAYERED as isize != 0 && SetLayeredWindowAttributes(hwnd, 0, 0, LWA_ALPHA) != 0 {
        return true;
    }
    SetWindowLongPtrW(hwnd, GWL_EXSTYLE, style);
    false
}

/// Shows the windows to paint on, where the views are. False: there are none.
unsafe fn show(to: &Windows, views: &[Option<Canvas>; 2]) -> bool {
    const STAY: u32 = SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOREDRAW;
    let null = std::ptr::null_mut();
    let Some(npp) = to.apart else {
        for (sci, view) in to.sci.iter().zip(views) {
            if view.is_none() {
                continue;
            }
            if !see_through(*sci) {
                hide(to);
                return false;
            }
            SetWindowRgn(*sci, null, 0);
        }
        return true;
    };
    if !see_through(npp) {
        return false;
    }
    for (sci, view) in to.sci.iter().zip(views) {
        match view.map(|v| v.place) {
            Some([x, y, w, h]) => {
                SetWindowPos(*sci, null, x, y, w, h, STAY | SWP_SHOWWINDOW);
            }
            None => {
                let still = STAY | SWP_NOMOVE | SWP_NOSIZE;
                SetWindowPos(*sci, null, 0, 0, 0, 0, still | SWP_HIDEWINDOW);
            }
        }
    }
    let still = STAY | SWP_NOMOVE | SWP_NOSIZE;
    SetWindowPos(npp, null, 0, 0, 0, 0, still | SWP_SHOWWINDOW);
    IsWindowVisible(npp) != 0
}

unsafe fn hide(to: &Windows) {
    match to.apart {
        Some(npp) => {
            for hwnd in [npp, to.sci[0], to.sci[1]] {
                let still = SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE;
                let null = std::ptr::null_mut();
                SetWindowPos(hwnd, null, 0, 0, 0, 0, still | SWP_HIDEWINDOW);
            }
        }
        None => {
            for sci in to.sci {
                // nothing of it is there again (see `Host::new`)
                SetWindowRgn(sci, CreateRectRgn(0, 0, 0, 0), 0);
                let more = (WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE) as isize;
                let style = GetWindowLongPtrW(sci, GWL_EXSTYLE);
                SetWindowLongPtrW(sci, GWL_EXSTYLE, style & !more);
            }
        }
    }
}

/// Shows or hides with [`is_showing`] set.
fn showing<R>(f: impl FnOnce() -> R) -> R {
    let before = SHOWING.with(|s| s.replace(true));
    let r = f();
    SHOWING.with(|s| s.set(before));
    r
}

/// What came of a painting.
pub struct Painted {
    /// For `ask::INK`.
    pub message: Writer,
    /// It is not what it was before.
    pub changed: bool,
    /// Whether the plugins paint is to be looked at after this time.
    pub again: Option<Duration>,
}

/// Has the plugins paint on the views, and takes what they painted.
/// `painted` tells them that a view was painted (`SCN_PAINTED`).
///
/// # Safety
/// The Scintilla windows of this thread; plugins are called.
pub unsafe fn cycle(
    to: &Windows,
    views: [Option<Canvas>; 2],
    painted: &mut dyn FnMut(usize),
) -> Painted {
    let subclassed = to.sci.map(|s| sci_subclassed(s));
    let wanted = MAY.with(|m| m.get()) || subclassed != [false; 2];
    let some = views.iter().any(|v| v.is_some());
    let (open, again) = state(|s| {
        s.views = views;
        let since = s.tried.map(|t| t.elapsed());
        let wait = since.filter(|_| !s.awake).and_then(|t| TRY.checked_sub(t));
        let open = wanted && some && wait.is_none();
        (open, wait.filter(|_| wanted && some))
    });
    let open = open && showing(|| show(to, &views));
    state(|s| s.shown = open);
    if open {
        KEYS.with(|k| k.set(views.map(|v| v.map_or(0, |v| ink::key(v.back)))));
    }
    for (view, sci) in to.sci.iter().enumerate() {
        if views[view].is_none() {
            continue;
        }
        if open {
            let dc = GetDC(*sci);
            if !dc.is_null() {
                fill(*sci, dc);
                ReleaseDC(*sci, dc);
            }
            if subclassed[view] {
                InvalidateRect(*sci, std::ptr::null(), 0);
                UpdateWindow(*sci);
            }
            ValidateRect(*sci, std::ptr::null());
        }
        painted(view);
    }
    let (message, changed) = take(to);
    state(|s| {
        if open {
            let paints = s.sent.iter().any(|v| !v.is_empty());
            s.quiet = if paints { 0 } else { s.quiet + 1 };
            s.awake = paints || s.awake && s.quiet < QUIET;
            s.tried = Some(Instant::now());
        }
        if !s.awake {
            // the memory is for those that paint
            s.pictures = [None, None];
        }
    });
    // inside NotepadEX the window is in the way of the editor
    if open && (to.apart.is_none() || !is_awake()) {
        showing(|| hide(to));
        state(|s| s.shown = false);
    }
    Painted {
        message,
        changed,
        again,
    }
}

/// What is on the windows now, for `ask::INK`, and whether that is new.
pub fn take(to: &Windows) -> (Writer, bool) {
    state(|s| {
        let (mut message, mut changed) = (Writer::default(), false);
        for (view, sci) in to.sci.iter().enumerate() {
            let size = s.views[view].map_or([0; 2], |v| [v.place[2], v.place[3]]);
            let mut pixels = None;
            if s.shown && size[0] > 0 && size[1] > 0 {
                let picture = &mut s.pictures[view];
                if picture.as_ref().is_none_or(|p| p.size != size) {
                    // (not both in memory at once)
                    *picture = None;
                    *picture = Picture::new(size);
                }
                pixels = picture.as_mut().and_then(|p| p.copy(*sci));
            }
            let key = ink::pixel(KEYS.with(|k| k.get())[view]);
            let size = size.map(|n| n.max(0) as usize);
            let new;
            (message, new) = s.sent[view].write(message, size, pixels.map(|p| (p, key)));
            changed |= new;
        }
        (message, changed)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::npp::win;
    use windows_sys::Win32::Foundation::{LPARAM, LRESULT, WPARAM};

    unsafe extern "system" fn proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
        if msg == WM_PAINT {
            paint(hwnd);
            return 0;
        }
        DefWindowProcW(hwnd, msg, w, l)
    }

    /// What a plugin does that is told of `SCN_PAINTED`.
    unsafe fn dot(hwnd: HWND, x: i32) {
        let dc = GetDC(hwnd);
        SetPixel(dc, x, 5, 0x00_00FF);
        ReleaseDC(hwnd, dc);
    }

    /// One that takes the window's messages.
    unsafe extern "system" fn plugin(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
        let r = proc(hwnd, msg, w, l);
        if msg == WM_PAINT {
            dot(hwnd, 200);
        }
        r
    }

    /// The tiles in a message about two views.
    fn found(message: &Writer) -> Vec<Vec<(isize, isize, bool)>> {
        let mut r = super::super::wire::Reader(&message.0);
        let mut view = || {
            let [_, _, _, n] = [(); 4].map(|()| r.number().unwrap());
            (0..n)
                .map(|_| {
                    let at = (r.number().unwrap(), r.number().unwrap());
                    (at.0, at.1, !r.bytes().unwrap().is_empty())
                })
                .collect()
        };
        vec![view(), view()]
    }

    /// `apart`: as in the process of a plugin, or inside NotepadEX.
    fn paints(apart: bool) {
        win::register_class("InkTestMain", proc);
        win::register_class("InkTestSci", proc);
        let view = Canvas {
            place: [10, 10, 300, 100],
            back: 0xFF_FFFF,
        };
        let views = [Some(view), None];
        // SAFETY: windows of this test.
        unsafe {
            let npp = win::window("InkTestMain", WS_POPUP, std::ptr::null_mut());
            SetWindowPos(npp, std::ptr::null_mut(), 0, 0, 400, 300, SWP_NOACTIVATE);
            let sci = [0, 1].map(|n| {
                let w = win::window("InkTestSci", WS_CHILD | WS_CLIPSIBLINGS, npp);
                own_window::set_view(w, n);
                w
            });
            if !apart {
                ShowWindow(npp, SW_SHOWNOACTIVATE);
                SetWindowPos(
                    sci[0],
                    std::ptr::null_mut(),
                    10,
                    10,
                    300,
                    100,
                    SWP_SHOWWINDOW,
                );
                SetWindowRgn(sci[0], CreateRectRgn(0, 0, 0, 0), 0);
            }
            let to = Windows {
                sci,
                apart: apart.then_some(npp),
            };
            // one that cannot paint gets no window, but is told
            let mut told = 0;
            let done = cycle(&to, views, &mut |_| told += 1);
            assert_eq!((told, found(&done.message)), (1, vec![vec![], vec![]]));
            assert!(!is_awake() && done.again.is_none());

            expect();
            let done = cycle(&to, views, &mut |v| dot(sci[v], 3));
            assert_eq!(found(&done.message)[0], [(0, 0, true)], "apart: {apart}");
            assert!(is_awake() && done.changed);
            // the same is not sent again
            let done = cycle(&to, views, &mut |v| dot(sci[v], 3));
            assert!(!done.changed && found(&done.message)[0].is_empty());
            // what it painted before is gone
            let done = cycle(&to, views, &mut |v| dot(sci[v], 140));
            let mut all = found(&done.message).remove(0);
            all.sort_unstable();
            assert_eq!(all, [(0, 0, false), (1, 0, true)]);

            SetWindowLongPtrW(sci[0], GWLP_WNDPROC, plugin as *const () as isize);
            let done = cycle(&to, views, &mut |_| ());
            assert!(!done.changed || found(&done.message)[0].len() == 1);
            let done = cycle(&to, views, &mut |v| dot(sci[v], 3));
            assert_eq!(found(&done.message)[0], [(0, 0, true)], "besides WM_PAINT");
            if !apart {
                let style = GetWindowLongPtrW(sci[0], GWL_EXSTYLE) as u32;
                assert_eq!(style & WS_EX_LAYERED, 0, "out of the way");
            }
            DestroyWindow(npp);
        }
    }

    #[test]
    fn painting_in_a_process_of_its_own() {
        // (each on a thread, with its own state)
        std::thread::spawn(|| paints(true)).join().unwrap();
    }

    /// Needs Windows itself: Wine has no layered windows inside others.
    #[test]
    fn painting_inside_notepadex() {
        std::thread::spawn(|| paints(false)).join().unwrap();
    }
}
