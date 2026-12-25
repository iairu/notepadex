//! Pictures: how they are asked for, how they are read, and what came back.

use egui::ColorImage;
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicU8, Ordering};

/// The most pixels a picture may have after it was made smaller.
const MOST_PIXELS: usize = 1 << 28;

/// How large an SVG picture is drawn.
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub enum Scale {
    /// Times its own size.
    Times(f32),
    /// So many pixels wide.
    Width(f32),
    /// So many pixels high.
    Height(f32),
    /// Within this width and height.
    Within(f32, f32),
    /// To be enlarged: the longer side gets `side` pixels, but the picture
    /// grows at least `least` and at most 8 times.
    Sharp { side: f32, least: f32 },
}

/// What is wanted of a picture.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct How {
    /// It is SVG.
    pub svg: Option<Scale>,
    /// It is TGA. (Such a file does not say so.)
    pub tga: bool,
    /// One wider or higher than this is made smaller.
    pub most: [u32; 2],
    /// The most pixels one may have before that.
    pub pixels: Option<u64>,
}

impl How {
    /// A picture of any other kind, as large as it is.
    pub fn whole() -> How {
        How {
            svg: None,
            tga: false,
            most: [u32::MAX; 2],
            pixels: None,
        }
    }

    pub fn within(side: u32) -> How {
        How {
            most: [side; 2],
            ..How::whole()
        }
    }

    pub fn svg(scale: Scale) -> How {
        How {
            svg: Some(scale),
            ..How::whole()
        }
    }
}

/// What the pixels are that come with an answer: four bytes each.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Shape {
    size: [u32; 2],
    /// Its size before it was drawn larger or smaller.
    source: [f32; 2],
    /// The colours are multiplied by the opacity.
    premultiplied: bool,
    /// It has more frames than this one.
    animated: bool,
}

/// A picture that was read.
pub struct Image {
    shape: Shape,
    pixels: Vec<u8>,
}

impl Image {
    /// Checks that `pixels` are what `shape` says.
    pub(super) fn new(shape: Shape, pixels: Vec<u8>) -> Result<Image, String> {
        let [w, h] = shape.size.map(|n| n as usize);
        let count = w.checked_mul(h).filter(|n| (1..=MOST_PIXELS).contains(n));
        let source = shape.source.iter().all(|n| n.is_finite() && *n > 0.0);
        if count.map(|n| n * 4) != Some(pixels.len()) || !source {
            return super::odd();
        }
        Ok(Image { shape, pixels })
    }

    pub fn animated(&self) -> bool {
        self.shape.animated
    }

    /// To show it.
    pub fn colours(&self) -> ColorImage {
        let size = self.shape.size.map(|n| n as usize);
        let image = match self.shape.premultiplied {
            true => ColorImage::from_rgba_premultiplied(size, &self.pixels),
            false => ColorImage::from_rgba_unmultiplied(size, &self.pixels),
        };
        let [w, h] = self.shape.source;
        image.with_source_size(egui::vec2(w, h))
    }

    /// To go on working with it.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn into_rgba(self) -> Option<image::RgbaImage> {
        let [w, h] = self.shape.size;
        image::RgbaImage::from_raw(w, h, self.pixels).filter(|_| !self.shape.premultiplied)
    }
}

/// How many frames a GIF has (counts image descriptors, roughly).
fn gif_frames(bytes: &[u8]) -> usize {
    // a graphic control extension precedes each frame of an animation
    bytes
        .windows(3)
        .filter(|w| w == &[0x21, 0xF9, 0x04])
        .count()
}

pub(super) fn read(bytes: &[u8], how: &How) -> Result<(Shape, Vec<u8>), String> {
    if let Some(scale) = how.svg {
        return svg(bytes, scale);
    }
    let error = |e: image::ImageError| e.to_string();
    let mut reader = image::ImageReader::new(std::io::Cursor::new(bytes));
    #[cfg(not(target_arch = "wasm32"))]
    if how.tga {
        reader.set_format(image::ImageFormat::Tga);
    }
    if !how.tga {
        reader = reader.with_guessed_format().map_err(|e| e.to_string())?;
    }
    if let Some(pixels) = how.pixels {
        let mut limits = image::Limits::default();
        limits.max_image_width = Some(16_384);
        limits.max_image_height = Some(16_384);
        limits.max_alloc = Some(pixels * 4);
        reader.limits(limits);
    }
    let mut picture = reader.decode().map_err(error)?;
    let source = [picture.width() as f32, picture.height() as f32];
    let [w, h] = how.most;
    if picture.width() > w || picture.height() > h {
        picture = picture.thumbnail(w, h);
    }
    let rgba = picture.into_rgba8();
    let shape = Shape {
        size: [rgba.width(), rgba.height()],
        source,
        premultiplied: false,
        animated: bytes.starts_with(b"GIF8") && gif_frames(bytes) > 1,
    };
    Ok((shape, rgba.into_raw()))
}

fn svg(bytes: &[u8], scale: Scale) -> Result<(Shape, Vec<u8>), String> {
    let tree = crate::md_images::parse_svg(bytes)?;
    let (w, h) = (tree.size().width(), tree.size().height());
    let times = match scale {
        Scale::Times(n) => n,
        Scale::Width(n) => n / w.max(1.0),
        Scale::Height(n) => n / h.max(1.0),
        Scale::Within(a, b) => (a / w.max(1.0)).min(b / h.max(1.0)),
        Scale::Sharp { side, least } => (side / w.max(h).max(1.0)).clamp(least, 8.0),
    };
    let image = crate::md_images::rasterize_svg(&tree, times)?;
    let shape = Shape {
        size: image.resolution().map(|n| n as u32),
        source: [w, h],
        premultiplied: true,
        animated: false,
    };
    let pixels = image.pixels().iter().flat_map(|p| p.to_array()).collect();
    Ok((shape, pixels))
}

pub(super) fn to_png(bytes: &[u8]) -> Result<Vec<u8>, String> {
    let image = image::load_from_memory(bytes).map_err(|e| e.to_string())?;
    let mut png = std::io::Cursor::new(Vec::new());
    image
        .write_to(&mut png, image::ImageFormat::Png)
        .map_err(|e| e.to_string())?;
    Ok(png.into_inner())
}

// ----- the fonts of SVG pictures -----------------------------------------------

const LOADED: u8 = 0;
const LACKING: u8 = 1;
const MISSED: u8 = 2;
static FONTS: AtomicU8 = AtomicU8::new(LOADED);

/// This process will not be able to load the system's fonts.
#[cfg(not(target_arch = "wasm32"))]
pub(super) fn no_fonts() {
    FONTS.store(LACKING, Ordering::Relaxed);
}

/// Whether the system's fonts can be loaded, asked when text needs them. If
/// not, [`fonts_were_missed`] from now on: another process has to do it.
#[cfg(not(target_arch = "wasm32"))]
pub fn may_load_fonts() -> bool {
    let missed = FONTS.compare_exchange(LACKING, MISSED, Ordering::Relaxed, Ordering::Relaxed);
    missed.is_err() && FONTS.load(Ordering::Relaxed) == LOADED
}

pub(super) fn fonts_were_missed() -> bool {
    FONTS.load(Ordering::Relaxed) == MISSED
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn answers_are_checked() {
        let shape = |size, source| Shape {
            size,
            source,
            premultiplied: false,
            animated: false,
        };
        let ok = |s: Shape, n: usize| Image::new(s, vec![0; n]).is_ok();
        assert!(ok(shape([2, 3], [2.0, 3.0]), 24));
        assert!(!ok(shape([2, 3], [2.0, 3.0]), 23));
        assert!(!ok(shape([0, 3], [2.0, 3.0]), 0));
        assert!(!ok(shape([u32::MAX, u32::MAX], [2.0, 3.0]), 4));
        assert!(!ok(shape([2, 3], [f32::NAN, 3.0]), 24));
        assert!(!ok(shape([2, 3], [0.0, 3.0]), 24));
    }
}
