//! Printing on Windows, as Notepad++ prints: the system's Print dialog
//! (`PrintDlg`, with the printer, its Properties, the page range, the
//! selection and the copies) and the pages drawn with GDI on the printer's
//! device context, so the printer driver gets text and its own fonts.

use crate::print::{Face, Measure, PageRanges, Paper, Sheet};
use crate::print_ui::Job;
use std::collections::HashMap;
use windows_sys::Win32::Foundation::{GlobalFree, RECT, SIZE};
use windows_sys::Win32::Graphics::Gdi::{
    CreateFontW, CreateSolidBrush, DeleteDC, DeleteObject, FillRect, GetDeviceCaps,
    GetTextExtentPoint32W, GetTextMetricsW, SelectObject, SetBkMode, SetTextAlign, SetTextColor,
    TextOutW, CLIP_DEFAULT_PRECIS, DEFAULT_CHARSET, DEFAULT_QUALITY, FW_BOLD, FW_NORMAL, HDC,
    HFONT, HORZRES, LOGPIXELSX, LOGPIXELSY, OUT_DEFAULT_PRECIS, PHYSICALHEIGHT, PHYSICALOFFSETX,
    PHYSICALOFFSETY, PHYSICALWIDTH, TA_BASELINE, TA_LEFT, TEXTMETRICW, TRANSPARENT, VERTRES,
};
use windows_sys::Win32::Storage::Xps::{EndDoc, EndPage, StartDocW, StartPage, DOCINFOW};
use windows_sys::Win32::UI::Controls::Dialogs::{
    CommDlgExtendedError, PrintDlgW, PD_ALLPAGES, PD_NOSELECTION, PD_PAGENUMS, PD_RETURNDC,
    PD_RETURNDEFAULT, PD_SELECTION, PD_USEDEVMODECOPIES, PRINTDLGW,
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

/// Prints `job`: with the Print dialog (File > Print...) or on the
/// default printer (Print Now). Returns what to tell the user.
pub fn print(job: &Job, ask: bool) -> Result<Option<String>, String> {
    if job.drawing.is_some() {
        // a drawing goes through the PDF viewer, which prints it
        let sheet = crate::print::Sheet::pdf(locale_paper(), false);
        let bytes = crate::print_ui::pdf(job, &sheet, &Default::default(), false)?;
        let path = std::env::temp_dir().join(format!("notepadex-{}.pdf", std::process::id()));
        std::fs::write(&path, bytes).map_err(|e| format!("{}: {e}", path.display()))?;
        crate::platform::open_with_system(&path.to_string_lossy()).map_err(|e| e.to_string())?;
        return Ok(Some(
            "The diagram opened as a PDF: print it from there".into(),
        ));
    }
    // (the default printer may ask for the name of a file)
    if crate::outside::kept_in("print", &job.title) {
        return Ok(None);
    }
    // SAFETY: plain Win32 calls on a PRINTDLGW this function owns.
    let mut pd: PRINTDLGW = unsafe { std::mem::zeroed() };
    pd.lStructSize = std::mem::size_of::<PRINTDLGW>() as u32;
    pd.hwndOwner = unsafe { GetActiveWindow() };
    pd.Flags = PD_USEDEVMODECOPIES | PD_ALLPAGES | PD_RETURNDC;
    pd.nFromPage = 1;
    pd.nToPage = 1;
    pd.nMinPage = 1;
    pd.nMaxPage = 0xffff;
    pd.nCopies = 1;
    pd.Flags |= if job.selection.is_some() {
        PD_SELECTION
    } else {
        PD_NOSELECTION
    };
    if !ask {
        pd.Flags |= PD_RETURNDEFAULT;
    }
    let ok = unsafe { PrintDlgW(&mut pd) };
    let free = |pd: &PRINTDLGW| unsafe {
        if !pd.hDevMode.is_null() {
            GlobalFree(pd.hDevMode);
        }
        if !pd.hDevNames.is_null() {
            GlobalFree(pd.hDevNames);
        }
    };
    if ok == 0 {
        free(&pd);
        let err = unsafe { CommDlgExtendedError() };
        return if err == 0 {
            Ok(None) // cancelled
        } else if !ask {
            Err("No printer is installed, or none is the default printer.".into())
        } else {
            Err(format!("The printer could not be opened (error {err:#x})."))
        };
    }
    let dc = pd.hDC;
    if dc.is_null() {
        free(&pd);
        return Err("The printer could not be opened.".into());
    }
    let result = draw(job, &pd, dc);
    unsafe { DeleteDC(dc) };
    free(&pd);
    result
}

fn draw(job: &Job, pd: &PRINTDLGW, dc: HDC) -> Result<Option<String>, String> {
    let caps = |i: u32| unsafe { GetDeviceCaps(dc, i as i32) } as f32;
    let dpi = (caps(LOGPIXELSX).max(1.0), caps(LOGPIXELSY).max(1.0));
    let to_pt = |v: f32, d: f32| v * 72.0 / d;
    let (pw, ph) = (caps(PHYSICALWIDTH), caps(PHYSICALHEIGHT));
    let (ox, oy) = (caps(PHYSICALOFFSETX), caps(PHYSICALOFFSETY));
    let (hr, vr) = (caps(HORZRES), caps(VERTRES));
    let sheet = Sheet {
        size: (to_pt(pw, dpi.0), to_pt(ph, dpi.1)),
        unprintable: [
            to_pt(oy, dpi.1),
            to_pt(ox, dpi.0),
            to_pt(pw - hr - ox, dpi.0),
            to_pt(ph - vr - oy, dpi.1),
        ],
    };
    let selection = !ask_default(pd) && pd.Flags & PD_SELECTION != 0;
    let ranges = if pd.Flags & PD_PAGENUMS != 0 {
        PageRanges(vec![(usize::from(pd.nFromPage), usize::from(pd.nToPage))])
    } else {
        PageRanges::default()
    };
    let o = &job.options;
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
    let lines = match (&job.selection, selection) {
        (Some(s), true) => s,
        _ => &job.lines,
    };
    let pages = crate::print::layout(lines, o, &sheet, &ranges, &mut gdi);

    let name = wide(&job.title);
    let info = DOCINFOW {
        cbSize: std::mem::size_of::<DOCINFOW>() as i32,
        lpszDocName: name.as_ptr(),
        lpszOutput: std::ptr::null(),
        lpszDatatype: std::ptr::null(),
        fwType: 0,
    };
    // SAFETY: GDI calls on the printer's device context.
    unsafe {
        if StartDocW(dc, &info) <= 0 {
            return Err("Cannot start printer document.".into());
        }
        SetBkMode(dc, TRANSPARENT as i32);
        SetTextAlign(dc, TA_BASELINE | TA_LEFT);
    }
    // the device's origin is the corner of the printable part
    let x = |pt: f32| (pt * dpi.0 / 72.0 - ox).round() as i32;
    let y = |pt: f32| (pt * dpi.1 / 72.0 - oy).round() as i32;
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
    // copies the driver does not make itself
    let copies = usize::from(pd.nCopies.max(1));
    for _ in 0..copies {
        for page in &pages {
            unsafe { StartPage(dc) };
            gdi.current = None;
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
            unsafe { EndPage(dc) };
        }
    }
    unsafe { EndDoc(dc) };
    drop(gdi);
    Ok(Some(format!("Printed \"{}\"", job.title)))
}

fn ask_default(pd: &PRINTDLGW) -> bool {
    pd.Flags & PD_RETURNDEFAULT != 0
}
