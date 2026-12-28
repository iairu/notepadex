//! Letters drawn by Windows: by GDI, or by DirectWrite
//! (Preferences > MISC. > rendering mode).
//!
//! egui draws the shapes of a font's glyphs itself, once for each glyph and
//! size, into a picture that all text is then put together from. Here
//! Windows draws a glyph for that picture instead. What cannot be drawn
//! (another system, an old Windows, a font it does not take) is `None`, and
//! egui draws it as before.

#[cfg(windows)]
mod directwrite;
#[cfg(windows)]
mod gdi;
#[cfg(windows)]
mod sfnt;

use std::sync::Arc;

/// The bytes of a font file, as egui has them.
pub type Blob = Arc<dyn AsRef<[u8]> + Send + Sync>;

/// What draws the letters.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Engine {
    Gdi,
    DirectWrite,
    /// DirectWrite into a bitmap of GDI, with the contrast that is set for
    /// the screen.
    DirectWriteDc,
}

/// A glyph to draw.
pub struct Request<'a> {
    pub font: &'a Blob,
    /// The face in the file.
    pub index: u32,
    /// Where a variable font is set to.
    pub axes: &'a [([u8; 4], f32)],
    pub glyph: u16,
    /// Pixels an em.
    pub size: f32,
    /// How far right of a whole pixel the glyph stands.
    pub shift: f32,
    pub look: Look,
}

/// How a glyph is fitted to the pixels.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Look {
    /// Shades of grey, up and down fitted to the pixels, across as the font
    /// was drawn.
    #[default]
    Natural,
    /// Shades of grey, with the stems on whole pixels: the anti-aliasing GDI
    /// has always had. Whole sizes and positions only.
    Fitted,
    /// No anti-aliasing: a pixel is covered or it is not. Whole sizes and
    /// positions only.
    Mono,
}

/// A drawn glyph: how much of each pixel it covers, row by row.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Letter {
    pub width: usize,
    pub height: usize,
    /// From the origin, on the baseline, to the first pixel; down is more.
    pub left: i32,
    pub top: i32,
    pub coverage: Vec<u8>,
}

/// Larger glyphs are left to egui, which does not keep them either.
#[cfg(windows)]
const LARGEST: i32 = 1024;

/// Draws a glyph. A blank one has no pixels.
#[cfg(windows)]
pub fn draw(engine: Engine, request: &Request) -> Option<Letter> {
    if !(1.0..=LARGEST as f32).contains(&request.size) {
        return None;
    }
    if request.look == Look::Mono {
        // GDI has the most practice in this. What it does not take (variable
        // fonts) DirectWrite draws, if it does so without grey.
        return gdi::draw(request).or_else(|| {
            directwrite::draw(request, directwrite::Way::LikeGdi)
                .filter(|l| l.coverage.iter().all(|v| matches!(v, 0 | 255)))
        });
    }
    match engine {
        Engine::Gdi => {
            gdi::draw(request).or_else(|| directwrite::draw(request, directwrite::Way::LikeGdi))
        }
        Engine::DirectWrite => directwrite::draw(request, directwrite::Way::Plain),
        Engine::DirectWriteDc => directwrite::draw(request, directwrite::Way::Dc),
    }
}

#[cfg(not(windows))]
pub fn draw(_: Engine, _: &Request) -> Option<Letter> {
    None
}

/// Lets go of the fonts that were used.
pub fn forget() {
    #[cfg(windows)]
    {
        gdi::forget();
        directwrite::forget();
    }
}

/// Which font this is: the same bytes in memory (kept, so that they are not
/// replaced by others at the same place).
#[cfg(windows)]
struct Key {
    font: Blob,
    index: u32,
    axes: Vec<([u8; 4], f32)>,
}

#[cfg(windows)]
impl Key {
    fn of(request: &Request) -> Key {
        Key {
            font: request.font.clone(),
            index: request.index,
            axes: request.axes.to_vec(),
        }
    }

    fn is(&self, request: &Request) -> bool {
        std::ptr::addr_eq(Arc::as_ptr(&self.font), Arc::as_ptr(request.font))
            && self.index == request.index
            && self.axes == request.axes
    }
}

#[cfg(all(test, windows))]
mod tests;
