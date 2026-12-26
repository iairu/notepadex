//! Windows: GDI copies what is on the screen into a picture in memory.

use super::{named, Screen};
use crate::{fit, Frame};
use std::ptr::{null, null_mut};
use windows_sys::core::BOOL;
use windows_sys::Win32::Foundation::{LPARAM, RECT};
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    DrawIconEx, GetCursorInfo, GetIconInfo, CURSORINFO, CURSOR_SHOWING, DI_NORMAL, ICONINFO,
    MONITORINFOF_PRIMARY,
};

struct Monitor {
    /// `\\.\DISPLAY1`
    device: String,
    at: RECT,
    main: bool,
}

impl Monitor {
    fn size(&self) -> (usize, usize) {
        let RECT {
            left,
            top,
            right,
            bottom,
        } = self.at;
        (
            (right - left).max(0) as usize,
            (bottom - top).max(0) as usize,
        )
    }
}

fn monitors() -> Vec<Monitor> {
    unsafe extern "system" fn each(m: HMONITOR, _: HDC, _: *mut RECT, all: LPARAM) -> BOOL {
        // SAFETY: `all` is the list below, which outlives the call of
        // EnumDisplayMonitors, and `info` says how large it is.
        unsafe {
            let all = &mut *(all as *mut Vec<Monitor>);
            let mut info: MONITORINFOEXW = std::mem::zeroed();
            info.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
            if GetMonitorInfoW(m, (&raw mut info).cast()) != 0 {
                let name = info.szDevice;
                let end = name.iter().position(|c| *c == 0).unwrap_or(name.len());
                all.push(Monitor {
                    device: String::from_utf16_lossy(&name[..end]),
                    at: info.monitorInfo.rcMonitor,
                    main: info.monitorInfo.dwFlags & MONITORINFOF_PRIMARY != 0,
                });
            }
        }
        1
    }
    let mut all: Vec<Monitor> = Vec::new();
    // SAFETY: the callback gets the pointer only during this call.
    unsafe {
        EnumDisplayMonitors(null_mut(), null(), Some(each), &raw mut all as LPARAM);
    }
    all.sort_by_key(|m| !m.main);
    all
}

pub fn screens() -> Result<Vec<Screen>, String> {
    let all = monitors();
    if all.is_empty() {
        return Err("Windows names no screen".into());
    }
    let screen = |(n, m): (usize, &Monitor)| Screen {
        id: m.device.clone(),
        name: named(n, m.size().0, m.size().1, m.main),
    };
    Ok(all.iter().enumerate().map(screen).collect())
}

/// The picture in memory.
struct Canvas {
    dc: HDC,
    bitmap: HBITMAP,
    old: HGDIOBJ,
    bits: *mut u8,
    width: usize,
    height: usize,
}

impl Canvas {
    fn new(width: usize, height: usize) -> Option<Canvas> {
        // SAFETY: everything that was made is let go again when a later
        // step fails, and otherwise in `drop`. `bits` is valid as long as
        // the bitmap is.
        unsafe {
            let dc = CreateCompatibleDC(null_mut());
            if dc.is_null() {
                return None;
            }
            let mut info: BITMAPINFO = std::mem::zeroed();
            info.bmiHeader = BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width as i32,
                // the first line is at the top
                biHeight: -(height as i32),
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB,
                ..std::mem::zeroed()
            };
            let mut bits = null_mut();
            let bitmap = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
            if bitmap.is_null() || bits.is_null() {
                DeleteDC(dc);
                return None;
            }
            let old = SelectObject(dc, bitmap);
            Some(Canvas {
                dc,
                bitmap,
                old,
                bits: bits.cast(),
                width,
                height,
            })
        }
    }
}

impl Drop for Canvas {
    fn drop(&mut self) {
        // SAFETY: made in `new`, and let go once.
        unsafe {
            SelectObject(self.dc, self.old);
            DeleteObject(self.bitmap);
            DeleteDC(self.dc);
        }
    }
}

pub struct Eye {
    device: String,
    canvas: Option<Canvas>,
}

impl Eye {
    pub fn open(id: &str) -> Result<Eye, String> {
        Ok(Eye {
            device: id.into(),
            canvas: None,
        })
    }

    pub fn look(&mut self) -> Result<Option<Frame>, String> {
        // (it may have moved, or have another size now)
        let all = monitors();
        let Some(m) = all.iter().find(|m| m.device == self.device) else {
            return match all.is_empty() {
                // while the computer sleeps or is locked
                true => Ok(None),
                false => Err("the screen was unplugged".into()),
            };
        };
        let (w, h) = m.size();
        if w == 0 || h == 0 {
            return Ok(None);
        }
        let (width, height) = fit(w, h);
        if !matches!(&self.canvas, Some(c) if (c.width, c.height) == (width, height)) {
            self.canvas = Canvas::new(width, height);
        }
        let Some(c) = &self.canvas else {
            return Err("there is not enough memory for a picture of the screen".into());
        };
        // SAFETY: the screen's DC is given back, and the bits are read
        // after GDI is done with them, within the size they were made with.
        unsafe {
            let screen = GetDC(null_mut());
            if screen.is_null() {
                return Ok(None);
            }
            let done = if (width, height) == (w, h) {
                let (x, y) = (m.at.left, m.at.top);
                BitBlt(c.dc, 0, 0, w as i32, h as i32, screen, x, y, SRCCOPY)
            } else {
                SetStretchBltMode(c.dc, HALFTONE);
                SetBrushOrgEx(c.dc, 0, 0, null_mut());
                StretchBlt(
                    c.dc,
                    0,
                    0,
                    width as i32,
                    height as i32,
                    screen,
                    m.at.left,
                    m.at.top,
                    w as i32,
                    h as i32,
                    SRCCOPY,
                )
            };
            ReleaseDC(null_mut(), screen);
            if done == 0 {
                // the lock screen and the questions of Windows are nobody's
                return Ok(None);
            }
            pointer(c, &m.at, w);
            GdiFlush();
            let bits = std::slice::from_raw_parts(c.bits, width * height * 4);
            let mut pixels = bits.to_vec();
            // blue comes first there
            for p in pixels.as_chunks_mut::<4>().0 {
                *p = [p[2], p[1], p[0], 255];
            }
            Ok(Some(Frame {
                width,
                height,
                pixels,
            }))
        }
    }
}

/// Draws the mouse pointer, which is not in the picture.
///
/// # Safety
/// `c` has to be whole.
unsafe fn pointer(c: &Canvas, screen: &RECT, width: usize) {
    // SAFETY: the structures say how large they are; the bitmaps that
    // GetIconInfo makes are let go.
    unsafe {
        let mut info: CURSORINFO = std::mem::zeroed();
        info.cbSize = size_of::<CURSORINFO>() as u32;
        if GetCursorInfo(&mut info) == 0 || info.flags & CURSOR_SHOWING == 0 {
            return;
        }
        let mut icon: ICONINFO = std::mem::zeroed();
        if GetIconInfo(info.hCursor, &mut icon) == 0 {
            return;
        }
        for bitmap in [icon.hbmMask, icon.hbmColor] {
            if !bitmap.is_null() {
                DeleteObject(bitmap);
            }
        }
        let by = |n: i32| (i64::from(n) * c.width as i64 / width.max(1) as i64) as i32;
        let x = by(info.ptScreenPos.x - screen.left) - icon.xHotspot as i32;
        let y = by(info.ptScreenPos.y - screen.top) - icon.yHotspot as i32;
        DrawIconEx(c.dc, x, y, info.hCursor, 0, 0, 0, null_mut(), DI_NORMAL);
    }
}
