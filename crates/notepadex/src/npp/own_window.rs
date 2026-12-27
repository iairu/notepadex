//! The windows of [`super::own`]: which Scintilla window has which view, and
//! how those of plugins are painted, scrolled and clicked. This runs where
//! the plugin does, in NotepadEX or in a process of its own.

use super::msgs::SCN_DOUBLECLICK;
use super::own::{self, Page, FIRST, MARGIN};
use super::win::ScNotification;
use super::wire::{Reader, Writer};
use std::cell::RefCell;
use windows_sys::Win32::Foundation::{HWND, LPARAM, RECT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::UI::Controls::SetScrollInfo;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::SetFocus;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

thread_local! {
    /// The Scintilla windows of this process with their views. (Not in the
    /// window's user data: AnalysePlugin keeps something of its own there.)
    static VIEWS: RefCell<Vec<(HWND, usize)>> = const { RefCell::new(Vec::new()) };
}

pub fn view_of(hwnd: HWND) -> Option<usize> {
    VIEWS.with(|v| v.borrow().iter().find(|(h, _)| *h == hwnd).map(|v| v.1))
}

/// Whether `hwnd` is one of the two editors.
pub fn is_editor(hwnd: HWND) -> bool {
    view_of(hwnd).is_some_and(|view| view < FIRST)
}

pub fn set_view(hwnd: HWND, view: usize) {
    forget(hwnd);
    if !hwnd.is_null() {
        VIEWS.with(|v| v.borrow_mut().push((hwnd, view)));
    }
}

/// The window is gone: Windows gives its handle to another one later.
pub fn forget(hwnd: HWND) {
    VIEWS.with(|v| v.borrow_mut().retain(|(h, _)| *h != hwnd));
}

/// The timer that tries again what could not be painted.
const RETRY: usize = 0x5C1;

/// How NotepadEX is asked a question of [`own`]; None when it cannot answer
/// now (it shows a file dialog, say).
pub type Ask = fn(Writer) -> Option<Vec<u8>>;

unsafe fn repaint(hwnd: HWND) {
    InvalidateRect(hwnd, std::ptr::null(), 0);
}

unsafe fn paint(hwnd: HWND, view: usize, ask: Ask) {
    // NotepadEX is asked before the painting begins: it may call the plugin
    let dc = GetDC(hwnd);
    let mut look: LOGFONTW = std::mem::zeroed();
    look.lfHeight = -(10 * GetDeviceCaps(dc, LOGPIXELSY as i32) / 72);
    for (to, from) in look.lfFaceName.iter_mut().zip("Consolas".encode_utf16()) {
        *to = from;
    }
    let font = CreateFontIndirectW(&raw const look);
    let old = SelectObject(dc, font);
    let mut tm: TEXTMETRICW = std::mem::zeroed();
    GetTextMetricsW(dc, &raw mut tm);
    SelectObject(dc, old);
    ReleaseDC(hwnd, dc);
    let cell = (tm.tmAveCharWidth.max(1), tm.tmHeight.max(1));
    let mut all: RECT = std::mem::zeroed();
    GetClientRect(hwnd, &raw mut all);
    let rows = (all.bottom / cell.1).max(1) as usize;
    let cols = (all.right / cell.0).max(0) as usize + 1;
    let page = ask(own::page_question(view, rows, cols, cell)).and_then(|p| Page::read(&p));

    let mut ps: PAINTSTRUCT = std::mem::zeroed();
    let dc = BeginPaint(hwnd, &raw mut ps);
    if let Some(page) = &page {
        let old = SelectObject(dc, font);
        SetTextColor(dc, page.colours[0]);
        SetBkColor(dc, page.colours[1]);
        // every row is filled, those after the text too
        for row in 0..=rows {
            let y = row as i32 * cell.1;
            let r = RECT {
                top: y,
                bottom: y + cell.1,
                ..all
            };
            let text = page.lines.get(row).map_or(&[][..], |l| l);
            ExtTextOutW(
                dc,
                MARGIN,
                y,
                ETO_OPAQUE,
                &raw const r,
                text.as_ptr(),
                text.len() as u32,
                std::ptr::null(),
            );
        }
        SelectObject(dc, old);
    }
    EndPaint(hwnd, &raw const ps);
    DeleteObject(font);
    let Some(page) = page else {
        SetTimer(hwnd, RETRY, 200, None);
        return;
    };
    let mut info: SCROLLINFO = std::mem::zeroed();
    info.cbSize = std::mem::size_of::<SCROLLINFO>() as u32;
    info.fMask = SIF_RANGE | SIF_PAGE | SIF_POS;
    info.nMax = page.total.saturating_sub(1) as i32;
    info.nPage = rows as u32;
    info.nPos = page.top as i32;
    SetScrollInfo(hwnd, SB_VERT, &raw const info, 1);
}

/// The caret goes where the mouse is: its position and line.
fn click(view: usize, l: LPARAM, ask: Ask) -> Option<(isize, isize)> {
    let (x, y) = (l as i16 as i32, (l >> 16) as i16 as i32);
    let out = ask(own::click_question(view, x, y))?;
    let mut r = Reader(&out);
    Some((r.number()?, r.number()?))
}

/// Answers what Windows sends to a window a plugin made; None for what does
/// not matter here. `view` gives its view, and makes it one if need be.
///
/// # Safety
/// A message of `hwnd`, a Scintilla window of this thread.
pub unsafe fn window(
    hwnd: HWND,
    msg: u32,
    w: WPARAM,
    l: LPARAM,
    view: fn(HWND) -> Option<usize>,
    ask: Ask,
) -> Option<isize> {
    let scroll = |lines: isize, pages: isize, to: Option<usize>| {
        if let Some(view) = view(hwnd) {
            ask(own::scroll_question(view, lines, pages, to));
        }
        repaint(hwnd);
    };
    match msg {
        WM_PAINT => match view(hwnd) {
            Some(view) => paint(hwnd, view, ask),
            None => {
                ValidateRect(hwnd, std::ptr::null());
                SetTimer(hwnd, RETRY, 200, None);
            }
        },
        WM_TIMER if w == RETRY => {
            KillTimer(hwnd, RETRY);
            repaint(hwnd);
        }
        // painting fills all of it
        WM_ERASEBKGND => return Some(1),
        WM_SIZE => repaint(hwnd),
        WM_MOUSEWHEEL => {
            let lines = (w >> 16) as i16 as isize * 3 / WHEEL_DELTA as isize;
            scroll(-lines, 0, None);
        }
        WM_VSCROLL => match (w & 0xFFFF) as i32 {
            SB_LINEUP => scroll(-1, 0, None),
            SB_LINEDOWN => scroll(1, 0, None),
            SB_PAGEUP => scroll(0, -1, None),
            SB_PAGEDOWN => scroll(0, 1, None),
            SB_THUMBTRACK | SB_THUMBPOSITION => {
                let mut info: SCROLLINFO = std::mem::zeroed();
                info.cbSize = std::mem::size_of::<SCROLLINFO>() as u32;
                info.fMask = SIF_TRACKPOS;
                GetScrollInfo(hwnd, SB_VERT, &raw mut info);
                scroll(0, 0, Some(info.nTrackPos.max(0) as usize));
            }
            SB_TOP => scroll(0, 0, Some(0)),
            SB_BOTTOM => scroll(0, 0, Some(i32::MAX as usize)),
            _ => {}
        },
        WM_LBUTTONDOWN => {
            SetFocus(hwnd);
            view(hwnd).and_then(|view| click(view, l, ask));
        }
        // AnalysePlugin goes to the line of the result
        WM_LBUTTONDBLCLK => {
            let (position, line) = view(hwnd).and_then(|view| click(view, l, ask))?;
            let id = GetDlgCtrlID(hwnd) as usize;
            let mut n = ScNotification::new(hwnd, id, SCN_DOUBLECLICK);
            (n.position, n.line) = (position, line);
            SendMessageW(GetParent(hwnd), WM_NOTIFY, id, &raw mut n as isize);
        }
        _ => return None,
    }
    Some(0)
}
