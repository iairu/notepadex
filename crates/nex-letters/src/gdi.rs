//! GDI: `GetGlyphOutlineW` with 65 shades of grey, or with none.
//!
//! GDI has whole sizes and whole positions only, and always fits the stems
//! to the pixels.

use crate::{sfnt, Key, Letter, Look, Request};
use std::ffi::c_void;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Mutex;
use windows::Win32::Foundation::HANDLE;
use windows::Win32::Graphics::Gdi::*;

/// A font given to GDI under a name of its own, for this program only.
struct Face {
    key: Key,
    /// None: GDI does not take it.
    font: Option<(HANDLE, Vec<u16>)>,
}

/// The font that is selected into the drawing surface.
struct Selected {
    font: HFONT,
    before: HGDIOBJ,
    /// The name's number, the size, and without shades of grey.
    what: (HANDLE, i32, bool),
}

#[derive(Default)]
struct Gdi {
    dc: HDC,
    faces: Vec<Face>,
    selected: Option<Selected>,
}

// SAFETY: a memory DC, fonts and font resources belong to the process; only
// one thread at a time gets to them, through the mutex.
unsafe impl Send for Gdi {}

static GDI: Mutex<Option<Gdi>> = Mutex::new(None);
static NAMES: AtomicU32 = AtomicU32::new(0);

impl Gdi {
    fn face(&mut self, request: &Request) -> Option<(HANDLE, Vec<u16>)> {
        if let Some(face) = self.faces.iter().find(|f| f.key.is(request)) {
            return face.font.clone();
        }
        let font = load(request);
        self.faces.push(Face {
            key: Key::of(request),
            font: font.clone(),
        });
        font
    }

    /// Selects a font in a size. False when GDI has put another in its place.
    fn select(&mut self, resource: HANDLE, name: &[u16], size: i32, mono: bool) -> bool {
        let what = (resource, size, mono);
        if (self.selected.as_ref()).is_some_and(|s| s.what == what) {
            return true;
        }
        self.deselect();
        let mut wanted = LOGFONTW {
            lfHeight: -size,
            lfCharSet: DEFAULT_CHARSET,
            lfQuality: if mono {
                NONANTIALIASED_QUALITY
            } else {
                ANTIALIASED_QUALITY
            },
            ..Default::default()
        };
        wanted.lfFaceName[..name.len()].copy_from_slice(name);
        // SAFETY: the structure is filled in, and the name in it ends in 0.
        // The font is let go of in `deselect`.
        unsafe {
            let font = CreateFontIndirectW(&wanted);
            if font.is_invalid() {
                return false;
            }
            let before = SelectObject(self.dc, font.into());
            self.selected = Some(Selected { font, before, what });
            let mut got = [0u16; 32];
            let len = GetTextFaceW(self.dc, Some(&mut got)).max(0) as usize;
            let same = got.get(..len).is_some_and(|g| {
                let end = g.iter().position(|c| *c == 0).unwrap_or(len);
                g[..end] == *name
            });
            if !same {
                self.deselect();
            }
            same
        }
    }

    fn deselect(&mut self) {
        if let Some(s) = self.selected.take() {
            // SAFETY: the font is selected nowhere else and used no more.
            unsafe {
                SelectObject(self.dc, s.before);
                let _ = DeleteObject(s.font.into());
            }
        }
    }
}

fn load(request: &Request) -> Option<(HANDLE, Vec<u16>)> {
    // GDI cannot set the axes of a variable font
    if !request.axes.is_empty() {
        return None;
    }
    let name = format!("NotepadEX {}", NAMES.fetch_add(1, Ordering::Relaxed));
    let file = sfnt::renamed((**request.font).as_ref(), request.index, &name)?;
    let len = u32::try_from(file.len()).ok()?;
    let count = 0u32;
    // SAFETY: the bytes are there during the call, which copies them.
    let resource =
        unsafe { AddFontMemResourceEx(file.as_ptr() as *const c_void, len, None, &count) };
    (!resource.is_invalid()).then(|| (resource, name.encode_utf16().collect()))
}

pub fn draw(request: &Request) -> Option<Letter> {
    let mut gdi = GDI.lock().unwrap_or_else(|e| e.into_inner());
    if gdi.is_none() {
        // SAFETY: a surface in memory, kept until the program ends.
        let dc = unsafe { CreateCompatibleDC(None) };
        if dc.is_invalid() {
            return None;
        }
        *gdi = Some(Gdi {
            dc,
            ..Default::default()
        });
    }
    let gdi = gdi.as_mut()?;
    let size = request.size.round() as i32;
    let (resource, name) = gdi.face(request)?;
    let mono = request.look == Look::Mono;
    if !gdi.select(resource, &name, size, mono) {
        return None;
    }
    let one = FIXED { fract: 0, value: 1 };
    let as_it_is = MAT2 {
        eM11: one,
        eM22: one,
        ..Default::default()
    };
    let kind = if mono { GGO_BITMAP } else { GGO_GRAY8_BITMAP };
    let format = GET_GLYPH_OUTLINE_FORMAT(kind.0 | GGO_GLYPH_INDEX.0);
    let glyph = u32::from(request.glyph);
    let mut metrics = GLYPHMETRICS::default();
    // SAFETY: the first call only asks for the size of the second's buffer.
    let bytes =
        unsafe { GetGlyphOutlineW(gdi.dc, glyph, format, &mut metrics, 0, None, &as_it_is) };
    if bytes == GDI_ERROR as u32 {
        return None;
    }
    if bytes == 0 {
        return Some(Letter::default());
    }
    let mut buffer = vec![0u8; bytes as usize];
    // SAFETY: the buffer is as long as it says.
    let written = unsafe {
        let to = Some(buffer.as_mut_ptr() as *mut c_void);
        GetGlyphOutlineW(gdi.dc, glyph, format, &mut metrics, bytes, to, &as_it_is)
    };
    let (width, height) = (metrics.gmBlackBoxX as usize, metrics.gmBlackBoxY as usize);
    let row = if mono {
        // a bit for each pixel
        width.div_ceil(32) * 4
    } else {
        width.next_multiple_of(4)
    };
    if written == GDI_ERROR as u32 || width == 0 || row.checked_mul(height)? > buffer.len() {
        return None;
    }
    let rows = buffer.chunks_exact(row).take(height);
    let coverage = if mono {
        rows.flat_map(|r| (0..width).map(|x| r[x / 8] & (0x80 >> (x % 8)) != 0))
            .map(|covered| if covered { 255 } else { 0 })
            .collect()
    } else {
        rows.flat_map(|r| &r[..width])
            // from 0 to 64
            .map(|v| (u32::from((*v).min(64)) * 255 / 64) as u8)
            .collect()
    };
    Some(Letter {
        width,
        height,
        left: metrics.gmptGlyphOrigin.x + request.shift.round() as i32,
        top: -metrics.gmptGlyphOrigin.y,
        coverage,
    })
}

pub fn forget() {
    let mut gdi = GDI.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(gdi) = gdi.as_mut() {
        gdi.deselect();
        for face in gdi.faces.drain(..) {
            if let Some((resource, _)) = face.font {
                // SAFETY: it came from AddFontMemResourceEx and is not selected.
                unsafe {
                    let _ = RemoveFontMemResourceEx(resource);
                }
            }
        }
    }
}
