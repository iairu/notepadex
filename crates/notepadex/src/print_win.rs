//! Printing on Windows: the system's Print dialog (`PrintDlg`, with the
//! printer, its Properties and the copies), which follows the Print window,
//! and the pages on the printer's device context. Text is drawn with GDI, as
//! Notepad++ draws it, so the printer driver gets text and its own fonts.
//! Everything else (formatted text, pictures, PDFs, several pages on a
//! sheet) comes as a PDF, and its sheets are sent as pictures.

use crate::print::{Face, Measure, PageRanges, Paper, Sheet};
use crate::print_setup::{chosen, PaperChoice, Setup};
use crate::print_source::{Job, Order};
use std::collections::HashMap;
use windows_sys::Win32::Foundation::{GlobalFree, RECT, SIZE};
use windows_sys::Win32::Graphics::Gdi::{
    CreateDCW, CreateFontW, CreateSolidBrush, DeleteDC, DeleteObject, FillRect, GetDeviceCaps,
    GetTextExtentPoint32W, GetTextMetricsW, SelectObject, SetBkMode, SetTextAlign, SetTextColor,
    StretchDIBits, TextOutW, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, CLIP_DEFAULT_PRECIS,
    DEFAULT_CHARSET, DEFAULT_QUALITY, DEVMODEW, DIB_RGB_COLORS, DMORIENT_LANDSCAPE,
    DMORIENT_PORTRAIT, DM_ORIENTATION, DM_PAPERLENGTH, DM_PAPERSIZE, DM_PAPERWIDTH, FW_BOLD,
    FW_NORMAL, HDC, HFONT, HORZRES, LOGPIXELSX, LOGPIXELSY, OUT_DEFAULT_PRECIS, PHYSICALHEIGHT,
    PHYSICALOFFSETX, PHYSICALOFFSETY, PHYSICALWIDTH, SRCCOPY, TA_BASELINE, TA_LEFT, TEXTMETRICW,
    TRANSPARENT, VERTRES,
};
use windows_sys::Win32::Storage::Xps::{AbortDoc, EndDoc, EndPage, StartDocW, StartPage, DOCINFOW};
use windows_sys::Win32::System::Memory::{GlobalLock, GlobalUnlock};
use windows_sys::Win32::UI::Controls::Dialogs::{
    CommDlgExtendedError, PrintDlgW, PD_ALLPAGES, PD_NOPAGENUMS, PD_NOSELECTION, PD_RETURNDC,
    PD_RETURNDEFAULT, PD_USEDEVMODECOPIES, PRINTDLGW,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::GetActiveWindow;

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// The paper of the user's region (Control Panel > Region).
pub fn locale_paper() -> Paper {
    use windows_sys::Win32::Globalization::{
        GetLocaleInfoEx, LOCALE_IPAPERSIZE, LOCALE_RETURN_NUMBER,
    };
    let mut value = [0u16; 2];
    // SAFETY: the buffer holds the DWORD LOCALE_RETURN_NUMBER writes.
    let n = unsafe {
        GetLocaleInfoEx(
            std::ptr::null(),
            LOCALE_IPAPERSIZE | LOCALE_RETURN_NUMBER,
            value.as_mut_ptr(),
            2,
        )
    };
    if n == 0 {
        return Paper::A4;
    }
    match u32::from(value[0]) | (u32::from(value[1]) << 16) {
        1 => Paper::Letter,
        5 => Paper::Legal,
        8 => Paper::A3,
        _ => Paper::A4,
    }
}

/// The fonts of a page in device units, and their measures in points.
struct Gdi {
    dc: HDC,
    dpi: (f32, f32),
    fonts: HashMap<Face, HFONT>,
    widths: HashMap<(Face, String), f32>,
    body: String,
    header_name: String,
    footer_name: String,
    sizes: HashMap<Face, f32>,
    styles: HashMap<Face, (bool, bool)>,
    current: Option<Face>,
}

impl Gdi {
    fn font(&mut self, face: Face) -> HFONT {
        if let Some(f) = self.fonts.get(&face) {
            return *f;
        }
        let (name, (bold, italic)) = match face {
            Face::Body { bold, italic } => (self.body.clone(), (bold, italic)),
            // (formatted text does not come here)
            Face::Prose { bold, italic } => (self.body.clone(), (bold, italic)),
            Face::Header | Face::Footer => (
                self.styles_name(face),
                self.styles.get(&face).copied().unwrap_or_default(),
            ),
        };
        let size = self.sizes.get(&face).copied().unwrap_or(10.0);
        let height = -(size * self.dpi.1 / 72.0).round() as i32;
        let name = wide(&name);
        // SAFETY: `name` is a NUL-terminated wide string.
        let f = unsafe {
            CreateFontW(
                height,
                0,
                0,
                0,
                (if bold { FW_BOLD } else { FW_NORMAL }) as i32,
                u32::from(italic),
                0,
                0,
                u32::from(DEFAULT_CHARSET),
                u32::from(OUT_DEFAULT_PRECIS),
                u32::from(CLIP_DEFAULT_PRECIS),
                u32::from(DEFAULT_QUALITY),
                0,
                name.as_ptr(),
            )
        };
        self.fonts.insert(face, f);
        f
    }

    fn styles_name(&self, face: Face) -> String {
        match face {
            Face::Header => self.header_name.clone(),
            _ => self.footer_name.clone(),
        }
    }

    fn select(&mut self, face: Face) {
        if self.current != Some(face) {
            let f = self.font(face);
            // SAFETY: a font made for this device context.
            unsafe { SelectObject(self.dc, f) };
            self.current = Some(face);
        }
    }

    fn metrics(&mut self, face: Face) -> TEXTMETRICW {
        self.select(face);
        // SAFETY: a TEXTMETRICW to fill.
        unsafe {
            let mut tm: TEXTMETRICW = std::mem::zeroed();
            GetTextMetricsW(self.dc, &mut tm);
            tm
        }
    }
}

impl Measure for Gdi {
    fn width(&mut self, face: Face, text: &str) -> f32 {
        if let Some(w) = self.widths.get(&(face, text.to_string())) {
            return *w;
        }
        self.select(face);
        let w: Vec<u16> = text.encode_utf16().collect();
        let mut size = SIZE { cx: 0, cy: 0 };
        // SAFETY: `w` holds `w.len()` characters.
        unsafe { GetTextExtentPoint32W(self.dc, w.as_ptr(), w.len() as i32, &mut size) };
        let pt = size.cx as f32 * 72.0 / self.dpi.0;
        if text.chars().count() == 1 {
            self.widths.insert((face, text.to_string()), pt);
        }
        pt
    }

    fn line_height(&mut self, face: Face) -> f32 {
        let tm = self.metrics(face);
        (tm.tmHeight + tm.tmExternalLeading) as f32 * 72.0 / self.dpi.1
    }

    fn ascent(&mut self, face: Face) -> f32 {
        let tm = self.metrics(face);
        tm.tmAscent as f32 * 72.0 / self.dpi.1
    }
}

impl Drop for Gdi {
    fn drop(&mut self) {
        for f in self.fonts.values() {
            // SAFETY: fonts made by CreateFontW, no longer selected once the
            // device context is deleted.
            unsafe { DeleteObject(*f) };
        }
    }
}

fn rgb(c: egui::Color32) -> u32 {
    u32::from(c.r()) | (u32::from(c.g()) << 8) | (u32::from(c.b()) << 16)
}

/// A printer that was chosen, and the sheet it prints on.
pub struct Printer {
    /// Its device context (an `HDC`), used by one thread at a time.
    dc: isize,
    /// The copies the driver does not make itself.
    copies: usize,
    dpi: (f32, f32),
    /// The size of the paper, and where the part begins that can be printed,
    /// in dots.
    paper: (f32, f32),
    origin: (f32, f32),
    sheet: Sheet,
}

impl Drop for Printer {
    fn drop(&mut self) {
        // SAFETY: the device context PrintDlgW made, deleted once.
        unsafe { DeleteDC(self.dc as HDC) };
    }
}

/// Whether `job` can be drawn as text with GDI.
pub fn as_text(job: &Job, setup: &Setup) -> bool {
    job.form(setup).is_none() && setup.each_sheet() == 1 && setup.watermark.trim().is_empty()
}

/// Writes the paper that was chosen into the settings of the printer.
///
/// # Safety
///
/// `mode` is a DEVMODEW in moveable memory, as PrintDlgW returns it.
unsafe fn set_paper(mode: windows_sys::Win32::Foundation::HGLOBAL, setup: &Setup, sheet: Sheet) {
    // SAFETY: locked while it is written; the caller vouches for the type.
    unsafe {
        let m = GlobalLock(mode) as *mut DEVMODEW;
        if m.is_null() {
            return;
        }
        let page = &mut (*m).Anonymous1.Anonymous1;
        let turned = sheet.size.0 > sheet.size.1;
        page.dmOrientation = match turned {
            true => DMORIENT_LANDSCAPE as i16,
            false => DMORIENT_PORTRAIT as i16,
        };
        (*m).dmFields |= DM_ORIENTATION;
        match setup.paper {
            PaperChoice::Automatic => {}
            PaperChoice::Named(p) => {
                // the DMPAPER_ numbers
                page.dmPaperSize = match p {
                    Paper::Letter => 1,
                    Paper::Tabloid => 3,
                    Paper::Legal => 5,
                    Paper::A3 => 8,
                    Paper::A4 => 9,
                    Paper::A5 => 11,
                };
                (*m).dmFields |= DM_PAPERSIZE;
            }
            PaperChoice::Custom(w, h) => {
                // tenths of a millimetre; DMPAPER_USER
                let tenths = |v: f32| (v * 10.0).round().clamp(1.0, 32_000.0) as i16;
                page.dmPaperSize = 256;
                page.dmPaperWidth = tenths(w);
                page.dmPaperLength = tenths(h);
                (*m).dmFields |= DM_PAPERSIZE | DM_PAPERWIDTH | DM_PAPERLENGTH;
            }
        }
        GlobalUnlock(mode);
    }
}

/// The printer to print on: chosen in the system's Print dialog if `ask`,
/// else the default one. `sheet` is the paper it is asked to have. None:
/// cancelled.
pub fn choose(setup: &Setup, sheet: Option<Sheet>, ask: bool) -> Result<Option<Printer>, String> {
    let new = || {
        // SAFETY: a PRINTDLGW of zeros is an empty one.
        let mut pd: PRINTDLGW = unsafe { std::mem::zeroed() };
        pd.lStructSize = std::mem::size_of::<PRINTDLGW>() as u32;
        pd
    };
    let free = |pd: &PRINTDLGW| {
        // SAFETY: memory PrintDlgW allocated for its caller to free.
        unsafe {
            if !pd.hDevMode.is_null() {
                GlobalFree(pd.hDevMode);
            }
            if !pd.hDevNames.is_null() {
                GlobalFree(pd.hDevNames);
            }
        }
    };
    let failed = || {
        // SAFETY: no arguments.
        let error = unsafe { CommDlgExtendedError() };
        if error == 0 {
            Ok(None) // cancelled
        } else if !ask {
            Err("No printer is installed, or none is the default printer.".to_string())
        } else {
            Err(format!(
                "The printer could not be opened (error {error:#x})."
            ))
        }
    };
    // the settings of the default printer, with the paper that was chosen
    let mut first = new();
    first.Flags = PD_RETURNDEFAULT;
    // SAFETY: a PRINTDLGW this function owns; hDevMode is a DEVMODEW.
    unsafe {
        if PrintDlgW(&mut first) != 0 && !first.hDevMode.is_null() {
            if let Some(sheet) = sheet {
                set_paper(first.hDevMode, setup, sheet);
            }
        } else if !ask {
            free(&first);
            return failed();
        }
    }
    let mut dc: HDC = std::ptr::null_mut();
    let mut copies = 1;
    if ask {
        let mut pd = new();
        // SAFETY: no arguments.
        pd.hwndOwner = unsafe { GetActiveWindow() };
        pd.Flags = PD_USEDEVMODECOPIES | PD_ALLPAGES | PD_RETURNDC | PD_NOPAGENUMS | PD_NOSELECTION;
        pd.nCopies = 1;
        pd.hDevMode = first.hDevMode;
        pd.hDevNames = first.hDevNames;
        // SAFETY: a PRINTDLGW this function owns.
        let ok = unsafe { PrintDlgW(&mut pd) };
        let error = (ok == 0).then(failed);
        // (it may have put others in their place)
        free(&pd);
        if let Some(error) = error {
            return error;
        }
        dc = pd.hDC;
        copies = usize::from(pd.nCopies.max(1));
    } else {
        // SAFETY: the memory is locked while the names are read; the offsets
        // are those PrintDlgW wrote, in characters from its start.
        unsafe {
            let names = GlobalLock(first.hDevNames) as *const u16;
            let mode = GlobalLock(first.hDevMode) as *const DEVMODEW;
            if !names.is_null() && !mode.is_null() {
                // a DEVNAMES: the offsets of the driver and of the device
                let (driver, device) = (*names, *names.add(1));
                dc = CreateDCW(
                    names.add(usize::from(driver)),
                    names.add(usize::from(device)),
                    std::ptr::null(),
                    mode,
                );
            }
            GlobalUnlock(first.hDevNames);
            GlobalUnlock(first.hDevMode);
        }
        free(&first);
    }
    if dc.is_null() {
        return Err("The printer could not be opened.".into());
    }
    // SAFETY: a device context that was just made.
    let caps = |i: u32| unsafe { GetDeviceCaps(dc, i as i32) } as f32;
    let dpi = (caps(LOGPIXELSX).max(1.0), caps(LOGPIXELSY).max(1.0));
    let to_pt = |v: f32, d: f32| v * 72.0 / d;
    let (pw, ph) = (caps(PHYSICALWIDTH), caps(PHYSICALHEIGHT));
    let (ox, oy) = (caps(PHYSICALOFFSETX), caps(PHYSICALOFFSETY));
    let (hr, vr) = (caps(HORZRES), caps(VERTRES));
    Ok(Some(Printer {
        dc: dc as isize,
        copies,
        dpi,
        paper: (pw, ph),
        origin: (ox, oy),
        sheet: Sheet {
            size: (to_pt(pw, dpi.0), to_pt(ph, dpi.1)),
            unprintable: [
                to_pt(oy, dpi.1),
                to_pt(ox, dpi.0),
                to_pt(pw - hr - ox, dpi.0),
                to_pt(ph - vr - oy, dpi.1),
            ],
        },
    }))
}

impl Printer {
    pub fn sheet(&self) -> Sheet {
        self.sheet
    }

    /// Prints what `each` draws: `count` sheets, as often as copies are due.
    fn document(
        &self,
        title: &str,
        count: usize,
        each: &mut dyn FnMut(usize) -> Result<(), String>,
    ) -> Result<Option<String>, String> {
        let dc = self.dc as HDC;
        let name = wide(title);
        let info = DOCINFOW {
            cbSize: std::mem::size_of::<DOCINFOW>() as i32,
            lpszDocName: name.as_ptr(),
            lpszOutput: std::ptr::null(),
            lpszDatatype: std::ptr::null(),
            fwType: 0,
        };
        // SAFETY: GDI calls on the printer's device context, here and below.
        if unsafe { StartDocW(dc, &info) } <= 0 {
            return Err("Cannot start printer document.".into());
        }
        for _ in 0..self.copies {
            for i in 0..count {
                let drawn = match unsafe { StartPage(dc) } > 0 {
                    true => each(i),
                    false => Err("The printer did not take the page.".into()),
                };
                if let Err(e) = drawn {
                    unsafe { AbortDoc(dc) };
                    return Err(e);
                }
                unsafe { EndPage(dc) };
            }
        }
        unsafe { EndDoc(dc) };
        Ok(Some(format!("Printed \"{title}\"")))
    }

    /// Prints the sheets of a PDF, drawn as pictures.
    pub fn sheets(&self, title: &str, pdf: Vec<u8>) -> Result<Option<String>, String> {
        /// Finer than this is not seen on paper.
        const DOTS: f32 = 400.0;
        let doc = crate::pdf_view::reader::Doc::open(pdf)?;
        let dc = self.dc as HDC;
        let scale = self.dpi.0.min(self.dpi.1).min(DOTS) / 72.0;
        self.document(title, doc.sizes.len(), &mut |i| {
            let image = doc.page(i, scale).ok_or("A page could not be drawn.")?;
            let [w, h] = image.resolution();
            // (blue, green, red and nothing)
            let dots = image.pixels().iter().flat_map(|p| [p.b(), p.g(), p.r(), 0]);
            let dots: Vec<u8> = dots.collect();
            // SAFETY: a BITMAPINFO of zeros is an empty one.
            let mut about: BITMAPINFO = unsafe { std::mem::zeroed() };
            about.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
            about.bmiHeader.biWidth = w as i32;
            // from the top
            about.bmiHeader.biHeight = -(h as i32);
            about.bmiHeader.biPlanes = 1;
            about.bmiHeader.biBitCount = 32;
            about.bmiHeader.biCompression = BI_RGB;
            // SAFETY: `dots` holds w * h pixels of four bytes.
            let lines = unsafe {
                StretchDIBits(
                    dc,
                    -self.origin.0 as i32,
                    -self.origin.1 as i32,
                    self.paper.0 as i32,
                    self.paper.1 as i32,
                    0,
                    0,
                    w as i32,
                    h as i32,
                    dots.as_ptr().cast(),
                    &about,
                    DIB_RGB_COLORS,
                    SRCCOPY,
                )
            };
            match lines {
                0 => Err("The printer did not take the page.".into()),
                _ => Ok(()),
            }
        })
    }

    /// Prints the lines of `job` as text.
    pub fn text(&self, job: &Job, order: &Order) -> Result<Option<String>, String> {
        let (dc, dpi) = (self.dc as HDC, self.dpi);
        let (ox, oy) = self.origin;
        let o = &order.options(job);
        let (hf, ff) = (o.header_font(), o.footer_font());
        let body = if job.editor_font.is_empty() {
            "Consolas".to_string()
        } else {
            job.editor_font.clone()
        };
        let mut sizes = HashMap::new();
        let mut styles = HashMap::new();
        for b in [false, true] {
            for i in [false, true] {
                sizes.insert(Face::Body { bold: b, italic: i }, o.body_font().size);
            }
        }
        sizes.insert(Face::Header, hf.size);
        sizes.insert(Face::Footer, ff.size);
        styles.insert(Face::Header, (hf.bold, hf.italic));
        styles.insert(Face::Footer, (ff.bold, ff.italic));
        let mut gdi = Gdi {
            dc,
            dpi,
            fonts: HashMap::new(),
            widths: HashMap::new(),
            body,
            header_name: hf.name.clone(),
            footer_name: ff.name.clone(),
            sizes,
            styles,
            current: None,
        };
        let (lines, _) = order.lines(job);
        let all = PageRanges::default();
        let pages = crate::print::layout(lines, o, &self.sheet, &all, &mut gdi);
        let wanted = chosen(pages.len(), &order.ranges, &order.setup);
        if wanted.is_empty() {
            return Err("None of the pages asked for is in the document.".into());
        }
        // the device's origin is the corner of the printable part
        let x = |pt: f32| (pt * dpi.0 / 72.0 - ox).round() as i32;
        let y = |pt: f32| (pt * dpi.1 / 72.0 - oy).round() as i32;
        // SAFETY: GDI calls on the printer's device context, here and below.
        let fill = |l: i32, t: i32, r: i32, b: i32, c: egui::Color32| unsafe {
            let brush = CreateSolidBrush(rgb(c));
            let rc = RECT {
                left: l,
                top: t,
                right: r.max(l + 1),
                bottom: b.max(t + 1),
            };
            FillRect(dc, &rc, brush);
            DeleteObject(brush);
        };
        self.document(&job.title, wanted.len(), &mut |i| {
            let page = &pages[wanted[i]];
            gdi.current = None;
            unsafe {
                SetBkMode(dc, TRANSPARENT as i32);
                SetTextAlign(dc, TA_BASELINE | TA_LEFT);
            }
            for (px, py, w, h, c) in &page.fills {
                fill(x(*px), y(*py), x(px + w), y(py + h), *c);
            }
            for (x1, ry, x2) in &page.rules {
                fill(x(*x1), y(*ry), x(*x2), y(*ry) + 1, egui::Color32::BLACK);
            }
            for t in &page.texts {
                gdi.select(t.face);
                let w: Vec<u16> = t.text.encode_utf16().collect();
                unsafe {
                    SetTextColor(dc, rgb(t.colour));
                    TextOutW(dc, x(t.x), y(t.y), w.as_ptr(), w.len() as i32);
                }
                if t.underline {
                    let width = gdi.width(t.face, &t.text);
                    let size = gdi.sizes.get(&t.face).copied().unwrap_or(10.0);
                    let top = y(t.y + size * 0.1);
                    let thick = ((size * 0.06 * dpi.1 / 72.0).round() as i32).max(1);
                    fill(x(t.x), top, x(t.x + width), top + thick, t.colour);
                }
            }
            Ok(())
        })
    }
}
