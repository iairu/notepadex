//! Crops pictures: reads a file and writes the part that is kept in the same
//! format, with the colour profile and the camera's notes that it had.

use image::codecs::{bmp, gif, ico, jpeg, png, webp};
use image::metadata::LoopCount;
use image::{AnimationDecoder, DynamicImage, ExtendedColorType, ImageDecoder, ImageFormat};
use serde::{Deserialize, Serialize};
use std::io::Cursor;

/// What to keep of a picture.
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct Part {
    /// Left, top, width and height: in pixels, or in the units of an SVG.
    pub at: [f32; 4],
    pub svg: bool,
    /// It is TGA. (Such a file does not say so.)
    pub tga: bool,
}

/// How good a JPEG is after it was written again, of 100.
const JPEG: u8 = 95;

pub(super) fn crop(bytes: &[u8], part: &Part) -> Result<Vec<u8>, String> {
    if part.svg {
        return svg(bytes, part.at);
    }
    let whole = part.at.map(|n| n.round().max(0.0) as u32);
    if whole[2] == 0 || whole[3] == 0 {
        return Err("nothing would be left of it".into());
    }
    raster(bytes, whole, part.tga).map_err(|e| e.to_string())
}

fn refuse<T>(why: &str) -> Result<T, Box<dyn std::error::Error>> {
    Err(why.into())
}

fn raster(bytes: &[u8], at: [u32; 4], tga: bool) -> Result<Vec<u8>, Box<dyn std::error::Error>> {
    let mut reader = image::ImageReader::new(Cursor::new(bytes));
    if !tga {
        reader = reader.with_guessed_format()?;
    }
    #[cfg(not(target_arch = "wasm32"))]
    if tga {
        reader.set_format(ImageFormat::Tga);
    }
    let format = reader.format().ok_or("its format is not known")?;
    match format {
        ImageFormat::Gif => return animation(bytes, at),
        ImageFormat::Png if png::PngDecoder::new(Cursor::new(bytes))?.is_apng()? => {
            return refuse("animated PNG pictures cannot be cropped");
        }
        ImageFormat::WebP if webp::WebPDecoder::new(Cursor::new(bytes))?.has_animation() => {
            return refuse("animated WebP pictures cannot be cropped");
        }
        // (its type: a cursor has a point it clicks with; and how many sizes)
        ImageFormat::Ico if bytes.get(2..6) != Some(&[1, 0, 1, 0]) => {
            return refuse("cursors, and icons of several sizes, cannot be cropped");
        }
        #[cfg(not(target_arch = "wasm32"))]
        ImageFormat::Tiff if !one_page(bytes) => {
            return refuse("a TIFF file with several pages cannot be cropped");
        }
        _ => {}
    }
    let mut decoder = reader.into_decoder()?;
    let profile = decoder.icc_profile().ok().flatten();
    let notes = decoder.exif_metadata().ok().flatten();
    let notes = notes.and_then(without_thumbnail);
    let picture = part_of(&DynamicImage::from_decoder(decoder)?, at)?;
    let deep = cfg!(not(target_arch = "wasm32")) && format == ImageFormat::Tiff
        || format == ImageFormat::Png;
    let picture = plain(picture, format == ImageFormat::Jpeg, deep);
    // (that of a CMYK picture is not for the RGB it is now)
    let profile = profile.filter(|p| {
        let grey = !picture.color().has_color();
        p.get(16..20) == Some(if grey { b"GRAY" } else { b"RGB " })
    });

    let mut out = Cursor::new(Vec::new());
    macro_rules! write {
        ($encoder:expr) => {{
            let mut encoder = $encoder;
            use image::ImageEncoder as _;
            // (not every format has a place for them)
            if let Some(profile) = profile {
                let _ = encoder.set_icc_profile(profile);
            }
            if let Some(notes) = notes {
                let _ = encoder.set_exif_metadata(notes);
            }
            picture.write_with_encoder(encoder)?
        }};
    }
    match format {
        ImageFormat::Png => write!(png::PngEncoder::new(&mut out)),
        ImageFormat::Jpeg => write!(jpeg::JpegEncoder::new_with_quality(&mut out, JPEG)),
        ImageFormat::WebP => write!(webp::WebPEncoder::new_lossless(&mut out)),
        ImageFormat::Bmp => write!(bmp::BmpEncoder::new(&mut out)),
        ImageFormat::Ico => write!(ico::IcoEncoder::new(&mut out)),
        #[cfg(not(target_arch = "wasm32"))]
        ImageFormat::Tiff => write!(image::codecs::tiff::TiffEncoder::new(&mut out)),
        #[cfg(not(target_arch = "wasm32"))]
        ImageFormat::Tga => write!(image::codecs::tga::TgaEncoder::new(&mut out)),
        _ => return refuse("pictures of its format cannot be cropped"),
    }
    Ok(out.into_inner())
}

fn part_of(
    picture: &DynamicImage,
    [x, y, w, h]: [u32; 4],
) -> Result<DynamicImage, Box<dyn std::error::Error>> {
    let inside = |from: u32, long: u32, all: u32| from.checked_add(long).is_some_and(|n| n <= all);
    if !inside(x, w, picture.width()) || !inside(y, h, picture.height()) {
        return refuse("the picture is another one now");
    }
    Ok(picture.crop_imm(x, y, w, h))
}

/// `picture` with pixels that every format can have. `deep`: 16 bits too.
fn plain(picture: DynamicImage, opaque: bool, deep: bool) -> DynamicImage {
    use ExtendedColorType as C;
    match ExtendedColorType::from(picture.color()) {
        C::L8 | C::Rgb8 => picture,
        C::Rgba8 if !opaque => picture,
        C::L16 | C::Rgb16 | C::Rgba16 if deep && !opaque => picture,
        C::La16 if deep && !opaque => picture.into_rgba16().into(),
        _ if picture.color().has_alpha() && !opaque => picture.into_rgba8().into(),
        _ => picture.into_rgb8().into(),
    }
}

/// A GIF, with all of its frames.
fn animation(bytes: &[u8], at: [u32; 4]) -> Result<Vec<u8>, Box<dyn std::error::Error>> {
    let decoder = gif::GifDecoder::new(Cursor::new(bytes))?;
    let repeat = match decoder.loop_count() {
        LoopCount::Infinite => gif::Repeat::Infinite,
        LoopCount::Finite(n) => gif::Repeat::Finite(u16::try_from(n.get()).unwrap_or(u16::MAX)),
    };
    let mut out = Vec::new();
    {
        let mut encoder = gif::GifEncoder::new_with_speed(&mut out, 10);
        let mut frames = decoder.into_frames();
        let mut next = frames.next().ok_or("it is empty")??;
        let mut first = true;
        loop {
            let delay = next.delay();
            let whole = DynamicImage::from(next.into_buffer());
            let part = part_of(&whole, at)?.into_rgba8();
            let after = frames.next().transpose()?;
            if first && after.is_some() {
                encoder.set_repeat(repeat)?;
            }
            first = false;
            encoder.encode_frame(image::Frame::from_parts(part, 0, 0, delay))?;
            match after {
                Some(after) => next = after,
                None => break,
            }
        }
    }
    Ok(out)
}

/// Reads numbers of a TIFF file, which says itself in which order their
/// bytes are. A camera's notes (EXIF) are such a file.
struct Tiff<'a> {
    bytes: &'a [u8],
    big: bool,
}

impl<'a> Tiff<'a> {
    fn new(bytes: &'a [u8]) -> Option<Self> {
        let big = match bytes.get(..4)? {
            b"II*\0" => false,
            b"MM\0*" => true,
            _ => return None,
        };
        Some(Tiff { bytes, big })
    }

    fn short(&self, at: usize) -> Option<usize> {
        let b = self.bytes.get(at..at.checked_add(2)?)?.try_into().ok()?;
        Some(usize::from(match self.big {
            true => u16::from_be_bytes(b),
            false => u16::from_le_bytes(b),
        }))
    }

    fn long(&self, at: usize) -> Option<usize> {
        let b = self.bytes.get(at..at.checked_add(4)?)?.try_into().ok()?;
        usize::try_from(match self.big {
            true => u32::from_be_bytes(b),
            false => u32::from_le_bytes(b),
        })
        .ok()
    }

    /// Where the first directory names the next one.
    fn link(&self) -> Option<usize> {
        let first = self.long(4)?;
        first.checked_add(2 + 12 * self.short(first)?)
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn one_page(bytes: &[u8]) -> bool {
    let next = Tiff::new(bytes).and_then(|t| t.long(t.link()?));
    next == Some(0)
}

/// The camera's notes without the small picture in them: that would still
/// show what was cut off. None: they cannot be read.
fn without_thumbnail(notes: Vec<u8>) -> Option<Vec<u8>> {
    let (link, clear) = {
        let t = Tiff::new(&notes)?;
        let link = t.link()?;
        let second = t.long(link)?;
        if second == 0 {
            return Some(notes);
        }
        let count = t.short(second)?;
        let mut clear = Vec::new();
        clear.push((second, second.checked_add(2 + 12 * count + 4)?));
        let entries = |tag: usize| {
            let t = &t;
            (0..count).filter_map(move |n| {
                let at = second + 2 + 12 * n;
                (t.short(at)? == tag).then_some(at)
            })
        };
        // a JPEG, or strips of pixels: where it is and how long
        for (place, long) in [(0x201, 0x202), (0x111, 0x117)] {
            let Some(place) = entries(place).next() else {
                continue;
            };
            let long = entries(long).next()?;
            // (one strip: several would be a list elsewhere)
            if t.long(place + 4)? != 1 || t.long(long + 4)? != 1 {
                return None;
            }
            let size = match t.short(long + 2)? {
                3 => t.short(long + 8)?,
                _ => t.long(long + 8)?,
            };
            let from = t.long(place + 8)?;
            clear.push((from, from.checked_add(size)?));
        }
        (link, clear)
    };
    let mut notes = notes;
    notes.get_mut(link..link + 4)?.fill(0);
    for (from, to) in clear {
        let end = to.min(notes.len());
        notes.get_mut(from..end)?.fill(0);
    }
    Some(notes)
}

// ----- SVG ----------------------------------------------------------------------

/// Changes where the drawing is seen through: its `viewBox`, and its width
/// and height. The shapes stay in the file as they are.
fn svg(bytes: &[u8], [x, y, w, h]: [f32; 4]) -> Result<Vec<u8>, String> {
    let text = std::str::from_utf8(bytes).map_err(|_| "it is not UTF-8 text")?;
    let old = crate::md_images::parse_svg(bytes)?.size();
    let (across, down) = (w / old.width(), h / old.height());
    if !(across > 0.0 && down > 0.0) {
        return Err("nothing would be left of it".into());
    }
    let (mark, body) = match text.strip_prefix('\u{feff}') {
        Some(body) => ("\u{feff}", body),
        None => ("", text),
    };
    let options = roxmltree::ParsingOptions {
        allow_dtd: true,
        ..Default::default()
    };
    let doc = roxmltree::Document::parse_with_options(body, options).map_err(|e| e.to_string())?;
    let root = doc.root_element();
    let attribute = |name: &str| {
        root.attribute_node(name)
            .filter(|a| a.namespace().is_none())
    };

    // the units of what is drawn, and how many of them a unit of the size is
    let seen = match attribute("viewBox") {
        Some(b) => {
            let n: Vec<f32> = b
                .value()
                .split([' ', ',', '\t', '\n', '\r'])
                .filter(|s| !s.is_empty())
                .filter_map(|s| s.parse().ok())
                .collect();
            let [x, y, w, h] = n[..] else {
                return Err("its viewBox could not be read".into());
            };
            [x, y, w, h]
        }
        None => [0.0, 0.0, old.width(), old.height()],
    };
    let (k, l) = (seen[2] / old.width(), seen[3] / old.height());
    if !(k > 0.0 && l > 0.0) || (k / l - 1.0).abs() > 0.01 {
        return Err("its width and height do not go with its viewBox".into());
    }
    let place = [seen[0] + x * k, seen[1] + y * l, w * k, h * l].map(short);
    let mut new = vec![("viewBox", place.join(" "))];
    for (name, times, own) in [("width", across, w), ("height", down, h)] {
        match attribute(name).map(|a| a.value().trim()) {
            // as large as where it is shown
            Some(v) if v.ends_with('%') => {}
            Some(v) => {
                let digits = v.trim_end_matches(|c: char| c.is_ascii_alphabetic());
                let n: f32 = digits
                    .trim()
                    .parse()
                    .map_err(|_| format!("its {name} could not be read"))?;
                new.push((name, format!("{}{}", short(n * times), &v[digits.len()..])));
            }
            None if attribute("viewBox").is_none() => new.push((name, short(own))),
            None => {}
        }
    }

    // from the end on, so that the places before stay
    let name = body[root.range()]
        .find(|c: char| c.is_whitespace() || matches!(c, '>' | '/'))
        .ok_or("its first tag could not be read")?;
    let mut edits: Vec<_> = new
        .into_iter()
        .map(|(key, value)| match attribute(key) {
            Some(a) => (a.range_value(), value),
            None => {
                let at = root.range().start + name;
                (at..at, format!(r#" {key}="{value}""#))
            }
        })
        .collect();
    edits.sort_by_key(|e| std::cmp::Reverse(e.0.start));
    let mut out = body.to_string();
    for (range, value) in edits {
        out.replace_range(range, &value);
    }
    let out = format!("{mark}{out}").into_bytes();
    // what else sets its size (a style) is not known here
    let size = crate::md_images::parse_svg(&out)?.size();
    let near = |a: f32, b: f32| (a - b).abs() <= 0.02 * b + 0.01;
    // (without a size of its own it has that of the viewBox)
    if !near(size.width() / size.height(), w / h) {
        return Err("its size is set in a way that is not known".into());
    }
    Ok(out)
}

/// `n` with as many digits as it needs.
fn short(n: f32) -> String {
    let n = (f64::from(n) * 1000.0).round() / 1000.0;
    // (no "-0")
    format!("{}", n + 0.0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{Rgba, RgbaImage};

    /// 40 × 30, each pixel another colour.
    fn picture() -> DynamicImage {
        RgbaImage::from_fn(40, 30, |x, y| Rgba([x as u8 * 6, y as u8 * 8, 90, 255])).into()
    }

    fn cut(bytes: &[u8], at: [f32; 4], svg: bool, tga: bool) -> Result<Vec<u8>, String> {
        crop(bytes, &Part { at, svg, tga })
    }

    const AT: [f32; 4] = [5.0, 7.0, 20.0, 10.0];

    #[test]
    fn every_format_stays_what_it_is() {
        for format in [
            ImageFormat::Png,
            ImageFormat::Jpeg,
            ImageFormat::Gif,
            ImageFormat::WebP,
            ImageFormat::Bmp,
            ImageFormat::Ico,
            ImageFormat::Tiff,
            ImageFormat::Tga,
        ] {
            let tga = format == ImageFormat::Tga;
            let mut file = Cursor::new(Vec::new());
            let source = match format {
                ImageFormat::Jpeg => picture().into_rgb8().into(),
                _ => picture(),
            };
            source.write_to(&mut file, format).unwrap();
            let file = file.into_inner();
            let old = image::load_from_memory_with_format(&file, format).unwrap();
            let new = cut(&file, AT, false, tga).unwrap_or_else(|e| panic!("{format:?}: {e}"));
            if !tga {
                assert_eq!(image::guess_format(&new).unwrap(), format);
            }
            let new = image::load_from_memory_with_format(&new, format).unwrap();
            assert_eq!((new.width(), new.height()), (20, 10), "{format:?}");
            // (a GIF has fewer colours from the start)
            let want = old.crop_imm(5, 7, 20, 10).into_rgba8();
            let most = if format == ImageFormat::Jpeg { 24 } else { 0 };
            for (a, b) in new.into_rgba8().pixels().zip(want.pixels()) {
                let far =
                    a.0.iter()
                        .zip(b.0)
                        .map(|(a, b)| a.abs_diff(b))
                        .max()
                        .unwrap();
                assert!(far <= most, "{format:?}: {a:?} {b:?}");
            }
        }
    }

    #[test]
    fn depth_profile_and_notes_are_kept() {
        use image::ImageEncoder as _;
        let mut profile = vec![7; 200];
        profile[16..20].copy_from_slice(b"RGB ");
        let deep = image::ImageBuffer::from_fn(40, 30, |x, _| image::Rgb([x as u16 * 1001, 3, 4]));
        let mut file = Vec::new();
        let mut encoder = png::PngEncoder::new(&mut file);
        encoder.set_icc_profile(profile.clone()).unwrap();
        encoder.set_exif_metadata(notes(false)).unwrap();
        DynamicImage::ImageRgb16(deep)
            .write_with_encoder(encoder)
            .unwrap();
        let new = cut(&file, AT, false, false).unwrap();
        let mut decoder = png::PngDecoder::new(Cursor::new(&new)).unwrap();
        assert_eq!(decoder.icc_profile().unwrap(), Some(profile));
        assert_eq!(decoder.exif_metadata().unwrap(), Some(notes(false)));
        let new = DynamicImage::from_decoder(decoder).unwrap();
        assert_eq!(new.as_rgb16().unwrap().get_pixel(0, 0).0, [5005, 3, 4]);
    }

    /// The notes of a camera: which way up, and with a small picture.
    fn notes(thumbnail: bool) -> Vec<u8> {
        let mut out = b"II*\0\x08\0\0\0".to_vec();
        let entry = |tag: u16, kind: u16, value: u32| {
            let mut e = tag.to_le_bytes().to_vec();
            e.extend(kind.to_le_bytes());
            e.extend(1u32.to_le_bytes());
            e.extend(value.to_le_bytes());
            e
        };
        out.extend(1u16.to_le_bytes());
        out.extend(entry(0x112, 3, 6));
        let next: u32 = if thumbnail { 26 } else { 0 };
        out.extend(next.to_le_bytes());
        if thumbnail {
            out.extend(2u16.to_le_bytes());
            out.extend(entry(0x201, 4, 56));
            out.extend(entry(0x202, 4, 5));
            out.extend(0u32.to_le_bytes());
            out.extend(b"SMALL");
        }
        out
    }

    #[test]
    fn the_small_picture_in_the_notes_goes() {
        assert_eq!(without_thumbnail(notes(false)), Some(notes(false)));
        let new = without_thumbnail(notes(true)).unwrap();
        assert!(!new.windows(5).any(|w| w == b"SMALL"));
        assert_eq!(new[..22], notes(false)[..22]);
        assert_eq!(new[22..], [0; 39]);
        assert_eq!(without_thumbnail(b"rubbish".to_vec()), None);
        let mut broken = notes(true);
        broken.truncate(40);
        assert_eq!(without_thumbnail(broken), None);
    }

    #[test]
    fn an_animation_goes_on() {
        let mut file = Vec::new();
        {
            let mut encoder = gif::GifEncoder::new(&mut file);
            encoder.set_repeat(gif::Repeat::Infinite).unwrap();
            for n in 0..3u8 {
                let frame = RgbaImage::from_pixel(40, 30, Rgba([n * 100, 0, 0, 255]));
                let delay = image::Delay::from_numer_denom_ms(70, 1);
                encoder
                    .encode_frame(image::Frame::from_parts(frame, 0, 0, delay))
                    .unwrap();
            }
        }
        let new = cut(&file, AT, false, false).unwrap();
        let decoder = gif::GifDecoder::new(Cursor::new(&new)).unwrap();
        assert!(matches!(decoder.loop_count(), LoopCount::Infinite));
        let frames = decoder.into_frames().collect_frames().unwrap();
        assert_eq!(frames.len(), 3);
        for (n, f) in frames.iter().enumerate() {
            assert_eq!(f.buffer().dimensions(), (20, 10));
            assert_eq!(f.buffer().get_pixel(3, 3).0[0], n as u8 * 100);
            assert_eq!(f.delay().numer_denom_ms(), (70, 1));
        }
    }

    #[test]
    fn what_would_lose_something_is_refused() {
        // two pages, one after the other
        let mut pages = b"II*\0\x08\0\0\0\0\0\x0e\0\0\0\0\0\0\0\0\0".to_vec();
        assert!(!one_page(&pages));
        pages[10] = 0;
        assert!(one_page(&pages));
        let mut icon = Cursor::new(Vec::new());
        picture().write_to(&mut icon, ImageFormat::Ico).unwrap();
        let mut icon = icon.into_inner();
        icon[4] = 2;
        assert!(cut(&icon, AT, false, false)
            .unwrap_err()
            .contains("several sizes"));
        let mut png = Cursor::new(Vec::new());
        picture().write_to(&mut png, ImageFormat::Png).unwrap();
        let png = png.into_inner();
        for at in [
            [30.0, 0.0, 20.0, 10.0],
            [0.0, 0.0, 0.0, 5.0],
            [0.0, 25.0, 5.0, 6.0],
        ] {
            assert!(cut(&png, at, false, false).is_err(), "{at:?}");
        }
        assert!(cut(b"nothing", AT, false, false).is_err());
    }

    #[test]
    fn an_svg_is_seen_through_a_smaller_window() {
        let svg = |tag: &str| {
            format!("<?xml version=\"1.0\"?>\n<!-- <svg> -->\n<svg {tag}>\n  <rect width='9' height='9'/>\n</svg>\n")
        };
        let ns = r#"xmlns="http://www.w3.org/2000/svg""#;
        for (old, new) in [
            (
                format!(r#"{ns} width="80" height="40""#),
                format!(r#"viewBox="10 5 20 10" {ns} width="20" height="10""#),
            ),
            (
                format!(r#"{ns} width="80mm" height="40mm" viewBox="-4 0 8 4""#),
                // (the frame is in pixels)
                String::new(),
            ),
            (
                format!(r#"viewBox='0,0 160,80' {ns} width='100%'"#),
                format!(r#"viewBox='10 5 20 10' {ns} width='100%'"#),
            ),
            (
                format!(r#"width="80px" viewBox="0 0 160 80" height="40px" {ns}"#),
                format!(r#"width="20px" viewBox="20 10 40 20" height="10px" {ns}"#),
            ),
        ] {
            let old = svg(&old);
            let made = cut(old.as_bytes(), [10.0, 5.0, 20.0, 10.0], true, false);
            let made = String::from_utf8(made.unwrap_or_else(|e| panic!("{old}: {e}"))).unwrap();
            if !new.is_empty() {
                assert_eq!(made, svg(&new));
            }
            let size = crate::md_images::parse_svg(made.as_bytes()).unwrap().size();
            assert!((size.width() - 20.0).abs() < 0.1, "{made}");
            assert!((size.height() - 10.0).abs() < 0.1, "{made}");
        }
        let odd = svg(&format!(
            r#"{ns} width="80" height="40" viewBox="0 0 10 10""#
        ));
        assert!(cut(odd.as_bytes(), AT, true, false).is_err());
    }
}
