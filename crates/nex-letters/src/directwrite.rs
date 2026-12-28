//! DirectWrite: in shades of grey or without, by itself or into a bitmap of
//! GDI.

use crate::{Blob, Key, Letter, Look, Request, LARGEST};
use std::mem::ManuallyDrop;
use std::sync::Mutex;
use windows::core::{implement, Interface, Result};
use windows::Win32::Foundation::{COLORREF, RECT};
use windows::Win32::Graphics::DirectWrite::*;
use windows::Win32::Graphics::Gdi::{
    GdiFlush, GetCurrentObject, GetObjectW, PatBlt, BITMAP, BLACKNESS, OBJ_BITMAP, WHITENESS,
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Way {
    /// As it recommends for the font and the size.
    Plain,
    /// Into a bitmap of GDI.
    Dc,
    /// As GDI draws: for the fonts GDI does not take, and for all that is
    /// on whole pixels.
    LikeGdi,
}

struct Face {
    key: Key,
    /// None: DirectWrite does not take it.
    face: Option<IDWriteFontFace3>,
}

/// A square bitmap of GDI that DirectWrite draws into.
struct Target {
    it: IDWriteBitmapRenderTarget,
    side: i32,
    /// Its pixels, of four bytes each. They live as long as `it`.
    bits: *const u8,
    /// From one row to the next.
    row: usize,
    /// The first row in memory is the lowest one.
    bottom_up: bool,
    rows: usize,
}

struct DirectWrite {
    factory: IDWriteFactory5,
    files: IDWriteInMemoryFontFileLoader,
    /// The contrast and gamma that are set for the screen.
    params: IDWriteRenderingParams,
    /// The bitmap of [`Way::Dc`].
    target: Option<Target>,
    faces: Vec<Face>,
}

// SAFETY: the factory and what it makes can be used from any thread, and the
// bitmap by one at a time: that is what the mutex sees to.
unsafe impl Send for DirectWrite {}

enum State {
    New,
    Ready(DirectWrite),
    /// This Windows has no DirectWrite, or an old one.
    Missing,
}

/// Never dropped: when the program ends, dwrite.dll may be gone first.
static STATE: Mutex<State> = Mutex::new(State::New);

/// Keeps the bytes of a font as long as DirectWrite reads them, so that it
/// needs no copy.
#[implement(IDWriteFontFileStream)]
struct Owner(Blob);

impl IDWriteFontFileStream_Impl for Owner_Impl {
    fn ReadFileFragment(
        &self,
        start: *mut *mut core::ffi::c_void,
        offset: u64,
        size: u64,
        context: *mut *mut core::ffi::c_void,
    ) -> Result<()> {
        let bytes = (*self.0).as_ref();
        let end = offset.checked_add(size);
        if end.is_none_or(|end| end > bytes.len() as u64) {
            return Err(windows::Win32::Foundation::E_INVALIDARG.into());
        }
        // SAFETY: the fragment is inside the bytes, checked above.
        unsafe {
            *start = bytes.as_ptr().add(offset as usize) as *mut _;
            *context = std::ptr::null_mut();
        }
        Ok(())
    }

    fn ReleaseFileFragment(&self, _: *mut core::ffi::c_void) {}

    fn GetFileSize(&self) -> Result<u64> {
        Ok((*self.0).as_ref().len() as u64)
    }

    fn GetLastWriteTime(&self) -> Result<u64> {
        Ok(0)
    }
}

impl DirectWrite {
    fn new() -> Result<DirectWrite> {
        // SAFETY: plain calls; the loader stays registered, as the factory
        // stays until the program ends.
        unsafe {
            let factory: IDWriteFactory5 = DWriteCreateFactory(DWRITE_FACTORY_TYPE_ISOLATED)?;
            let files = factory.CreateInMemoryFontFileLoader()?;
            factory.RegisterFontFileLoader(&files)?;
            Ok(DirectWrite {
                params: factory.CreateRenderingParams()?,
                factory,
                files,
                target: None,
                faces: Vec::new(),
            })
        }
    }

    fn face(&mut self, request: &Request) -> Option<IDWriteFontFace3> {
        if let Some(face) = self.faces.iter().find(|f| f.key.is(request)) {
            return face.face.clone();
        }
        let face = self.load(request).ok();
        self.faces.push(Face {
            key: Key::of(request),
            face: face.clone(),
        });
        face
    }

    fn load(&self, request: &Request) -> Result<IDWriteFontFace3> {
        let bytes = (**request.font).as_ref();
        let owner: IDWriteFontFileStream = Owner(request.font.clone()).into();
        let none = DWRITE_FONT_SIMULATIONS_NONE;
        // SAFETY: the bytes stay where they are as long as their owner, which
        // DirectWrite keeps with the file.
        unsafe {
            let file = self.files.CreateInMemoryFontFileReference(
                &self.factory,
                bytes.as_ptr() as *const _,
                u32::try_from(bytes.len())?,
                &owner,
            )?;
            if request.axes.is_empty() {
                return self
                    .factory
                    .CreateFontFaceReference(&file, request.index, none)?
                    .CreateFontFace();
            }
            let axes: Vec<_> = request
                .axes
                .iter()
                .map(|(tag, value)| DWRITE_FONT_AXIS_VALUE {
                    axisTag: DWRITE_FONT_AXIS_TAG(u32::from_le_bytes(*tag)),
                    value: *value,
                })
                .collect();
            self.factory
                .cast::<IDWriteFactory6>()?
                .CreateFontFaceReference(&file, request.index, none, &axes)?
                .CreateFontFace()?
                .cast()
        }
    }

    fn analyse(&self, face: &IDWriteFontFace3, request: &Request, way: Way) -> Result<Letter> {
        let mut mode = DWRITE_RENDERING_MODE1_GDI_CLASSIC;
        let mut fit = DWRITE_GRID_FIT_MODE_ENABLED;
        let mut measuring = DWRITE_MEASURING_MODE_GDI_CLASSIC;
        let mut size = request.size.round();
        let mut shift = request.shift.round();
        if request.look == Look::Mono {
            mode = DWRITE_RENDERING_MODE1_ALIASED;
        } else if way == Way::Plain {
            (measuring, size, shift) = (DWRITE_MEASURING_MODE_NATURAL, request.size, request.shift);
            // SAFETY: both results are written to variables of ours.
            unsafe {
                face.GetRecommendedRenderingMode(
                    size,
                    96.0,
                    96.0,
                    None,
                    false,
                    DWRITE_OUTLINE_THRESHOLD_ANTIALIASED,
                    measuring,
                    &self.params,
                    &mut mode,
                    &mut fit,
                )?;
            }
            // grey does without the ways that are for one direction only
            if mode == DWRITE_RENDERING_MODE1_DEFAULT || mode == DWRITE_RENDERING_MODE1_OUTLINE {
                mode = DWRITE_RENDERING_MODE1_NATURAL_SYMMETRIC;
            }
            fit = DWRITE_GRID_FIT_MODE_ENABLED;
        }
        let texture = DWRITE_TEXTURE_ALIASED_1x1;
        with_run(face, request.glyph, size, |run| {
            // SAFETY: the run and what it points to are there during the
            // call, and the buffer is as large as the bounds.
            unsafe {
                let analysis = self
                    .factory
                    .cast::<IDWriteFactory3>()?
                    .CreateGlyphRunAnalysis(
                        run,
                        None,
                        mode,
                        measuring,
                        fit,
                        DWRITE_TEXT_ANTIALIAS_MODE_GRAYSCALE,
                        shift,
                        0.0,
                    )?;
                let bounds = analysis.GetAlphaTextureBounds(texture)?;
                let Some((width, height)) = size_of(&bounds)? else {
                    return Ok(Letter::default());
                };
                let mut coverage = vec![0; width * height];
                analysis.CreateAlphaTexture(texture, &bounds, &mut coverage)?;
                Ok(Letter {
                    width,
                    height,
                    left: bounds.left,
                    top: bounds.top,
                    coverage,
                })
            }
        })
    }

    fn new_target(&self, side: u32) -> Result<Target> {
        // SAFETY: the bitmap is asked what it is before its bits are read.
        unsafe {
            let it = (self.factory.GetGdiInterop()?).CreateBitmapRenderTarget(None, side, side)?;
            it.SetPixelsPerDip(1.0)?;
            it.cast::<IDWriteBitmapRenderTarget1>()?
                .SetTextAntialiasMode(DWRITE_TEXT_ANTIALIAS_MODE_GRAYSCALE)?;
            let dc = it.GetMemoryDC();
            let mut map = BITMAP::default();
            let len = std::mem::size_of::<BITMAP>() as i32;
            let bitmap = GetCurrentObject(dc, OBJ_BITMAP);
            let got = GetObjectW(bitmap, len, Some(&mut map as *mut _ as *mut _));
            let side = side as i32;
            if got != len
                || map.bmBits.is_null()
                || map.bmBitsPixel != 32
                || map.bmWidth < side
                || map.bmHeight < side
                || map.bmWidthBytes < side * 4
            {
                return Err(failed());
            }
            // which way up it is, nobody says: a white dot in the first row
            PatBlt(dc, 0, 0, side, side, BLACKNESS).ok()?;
            PatBlt(dc, 0, 0, 1, 1, WHITENESS).ok()?;
            let _ = GdiFlush();
            let bits = map.bmBits as *const u8;
            Ok(Target {
                it,
                side,
                bits,
                row: map.bmWidthBytes as usize,
                bottom_up: *bits.add(1) == 0,
                rows: map.bmHeight as usize,
            })
        }
    }

    /// White on black, into the bitmap.
    fn on_dc(&mut self, face: &IDWriteFontFace3, request: &Request) -> Result<Letter> {
        // room for two ems to each side of the origin
        let side = (request.size.ceil() as u32 * 4 + 8).next_multiple_of(64);
        if side > LARGEST as u32 {
            return Err(failed());
        }
        if self.target.as_ref().is_none_or(|t| t.side < side as i32) {
            self.target = Some(self.new_target(side)?);
        }
        let Some(target) = &self.target else {
            return Err(failed());
        };
        let side = target.side;
        let origin = side / 2;
        let (size, shift, measuring) = if request.look == Look::Fitted {
            let (size, shift) = (request.size.round(), request.shift.round());
            (size, shift, DWRITE_MEASURING_MODE_GDI_CLASSIC)
        } else {
            (request.size, request.shift, DWRITE_MEASURING_MODE_NATURAL)
        };
        let mut bounds = RECT::default();
        // SAFETY: the bitmap belongs to the target, which we hold. It is a
        // DIB section of 32 bits and at least `side` large (`new_target`), and
        // its bits are read inside that size only.
        unsafe {
            let dc = target.it.GetMemoryDC();
            PatBlt(dc, 0, 0, side, side, BLACKNESS).ok()?;
            with_run(face, request.glyph, size, |run| {
                target.it.DrawGlyphRun(
                    origin as f32 + shift,
                    origin as f32,
                    measuring,
                    run,
                    &self.params,
                    COLORREF(0x00ff_ffff),
                    Some(&mut bounds),
                )
            })?;
            let bounds = RECT {
                left: bounds.left.max(0),
                top: bounds.top.max(0),
                right: bounds.right.min(side),
                bottom: bounds.bottom.min(side),
            };
            let Some((width, height)) = size_of(&bounds)? else {
                return Ok(Letter::default());
            };
            let _ = GdiFlush();
            let mut coverage = Vec::with_capacity(width * height);
            for y in bounds.top..bounds.bottom {
                let y = y as usize;
                let y = if target.bottom_up {
                    target.rows - 1 - y
                } else {
                    y
                };
                let row = target.bits.add(y * target.row + bounds.left as usize * 4);
                // grey: red, green and blue are the same
                coverage.extend((0..width).map(|x| *row.add(x * 4 + 1)));
            }
            Ok(Letter {
                width,
                height,
                left: bounds.left - origin,
                top: bounds.top - origin,
                coverage,
            })
        }
    }
}

fn failed() -> windows::core::Error {
    windows::Win32::Foundation::E_FAIL.into()
}

/// None: nothing in it.
fn size_of(bounds: &RECT) -> Result<Option<(usize, usize)>> {
    let (w, h) = (
        bounds.right.saturating_sub(bounds.left),
        bounds.bottom.saturating_sub(bounds.top),
    );
    if w <= 0 || h <= 0 {
        return Ok(None);
    }
    if w > LARGEST || h > LARGEST {
        return Err(failed());
    }
    Ok(Some((w as usize, h as usize)))
}

fn with_run<R>(
    face: &IDWriteFontFace3,
    glyph: u16,
    size: f32,
    draw: impl FnOnce(&DWRITE_GLYPH_RUN) -> Result<R>,
) -> Result<R> {
    let advance = 0.0;
    let offset = DWRITE_GLYPH_OFFSET::default();
    let mut run = DWRITE_GLYPH_RUN {
        fontFace: ManuallyDrop::new(Some(face.cast()?)),
        fontEmSize: size,
        glyphCount: 1,
        glyphIndices: &glyph,
        glyphAdvances: &advance,
        glyphOffsets: &offset,
        isSideways: false.into(),
        bidiLevel: 0,
    };
    let result = draw(&run);
    // SAFETY: once, and the run is not used after it.
    unsafe { ManuallyDrop::drop(&mut run.fontFace) };
    result
}

pub fn draw(request: &Request, way: Way) -> Option<Letter> {
    let mut state = STATE.lock().unwrap_or_else(|e| e.into_inner());
    if let State::New = *state {
        *state = DirectWrite::new().map_or(State::Missing, State::Ready);
    }
    let State::Ready(it) = &mut *state else {
        return None;
    };
    let face = it.face(request)?;
    // SAFETY: a plain call.
    if request.glyph >= unsafe { face.GetGlyphCount() } {
        return None;
    }
    match (way, request.look) {
        (Way::Dc, _) => it.on_dc(&face, request),
        (Way::Plain, Look::Fitted) => it.analyse(&face, request, Way::LikeGdi),
        _ => it.analyse(&face, request, way),
    }
    .ok()
}

pub fn forget() {
    let mut state = STATE.lock().unwrap_or_else(|e| e.into_inner());
    if let State::Ready(it) = &mut *state {
        it.faces.clear();
    }
}
