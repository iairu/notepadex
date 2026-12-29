//! NotepadEX: glyph outlines drawn by the program, for example by the system.

use alloc::sync::Arc;
use core::sync::atomic::{AtomicBool, Ordering};

use parking_lot::RwLock;

use crate::text::{Blob, GlyphBitmap, HintingTarget, VariationCoords};

/// A glyph of a font to draw.
pub struct OutlineRequest<'a> {
    pub font: &'a Blob,

    /// The face in the file.
    pub index: u32,

    /// Where a variable font is set to.
    pub coords: &'a VariationCoords,

    pub glyph_id: u32,

    /// Physical pixels an em.
    pub font_size_px: f32,

    /// How far right of a whole pixel the glyph stands, in physical pixels.
    pub subpixel_offset_px: f32,

    /// How the outline is to be fitted to the pixels.
    pub hinting_target: HintingTarget,
}

type RasterizeFn = dyn for<'a> Fn(&OutlineRequest<'a>) -> Option<GlyphBitmap> + Send + Sync;

static SET: AtomicBool = AtomicBool::new(false);
static RASTERIZER: RwLock<Option<Arc<RasterizeFn>>> = RwLock::new(None);

/// Draw the outlines of glyphs with `rasterizer`; where it returns `None`,
/// and without one, epaint draws them.
///
/// It is asked once for each glyph that goes into the font atlas. Glyphs that
/// are there already stay: set the fonts again to replace them.
pub fn set_outline_rasterizer(rasterizer: Option<Arc<RasterizeFn>>) {
    let mut current = RASTERIZER.write();
    SET.store(rasterizer.is_some(), Ordering::Release);
    *current = rasterizer;
}

pub(crate) fn outline_rasterizer() -> Option<Arc<RasterizeFn>> {
    if SET.load(Ordering::Acquire) {
        RASTERIZER.read().clone()
    } else {
        None
    }
}
