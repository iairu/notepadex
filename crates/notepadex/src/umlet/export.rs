//! Diagrams in other formats: SVG, PDF, PNG, JPEG, GIF, BMP and EPS, and
//! on paper.

use nex_umlet::Diagram;
use resvg::{tiny_skia, usvg};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    Svg,
    Pdf,
    Png,
    Jpg,
    Gif,
    Bmp,
    Eps,
}

impl Format {
    pub const ALL: [Format; 7] = [
        Format::Svg,
        Format::Pdf,
        Format::Png,
        Format::Jpg,
        Format::Gif,
        Format::Bmp,
        Format::Eps,
    ];

    pub fn extension(self) -> &'static str {
        match self {
            Format::Svg => "svg",
            Format::Pdf => "pdf",
            Format::Png => "png",
            Format::Jpg => "jpg",
            Format::Gif => "gif",
            Format::Bmp => "bmp",
            Format::Eps => "eps",
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Format::Svg => "SVG drawing",
            Format::Pdf => "PDF document",
            Format::Png => "PNG picture",
            Format::Jpg => "JPEG picture",
            Format::Gif => "GIF picture",
            Format::Bmp => "BMP picture",
            Format::Eps => "Encapsulated PostScript",
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub fn of(name: &str) -> Option<Format> {
        let name = name.trim_start_matches('.');
        if name.eq_ignore_ascii_case("jpeg") {
            return Some(Format::Jpg);
        }
        Format::ALL
            .into_iter()
            .find(|f| name.eq_ignore_ascii_case(f.extension()))
    }
}

/// Pixels per diagram point of the pictures, as sharp screens show them.
const SCALE: f32 = 2.0;
/// PDF points per diagram point: a diagram is measured in 1/96 inch.
const POINTS: f32 = 0.75;

/// `d` as a file of `format`.
pub fn bytes(d: &Diagram, format: Format) -> Result<Vec<u8>, String> {
    let svg = || nex_umlet::export::svg(d, false);
    match format {
        Format::Svg => Ok(svg().into_bytes()),
        Format::Eps => Ok(nex_umlet::export::eps(d).into_bytes()),
        Format::Pdf => pdf(&svg(), "", None),
        _ => {
            let image = picture(d)?;
            let [w, h] = image.resolution().map(|v| v as u32);
            // (nothing shows through: the ground is white)
            let rgb: Vec<u8> = image
                .pixels()
                .iter()
                .flat_map(|p| [p.r(), p.g(), p.b()])
                .collect();
            let rgb = image::RgbImage::from_raw(w, h, rgb).ok_or("the picture is too large")?;
            let (out, kind) = match format {
                Format::Jpg => (rgb.into(), image::ImageFormat::Jpeg),
                Format::Bmp => (rgb.into(), image::ImageFormat::Bmp),
                Format::Gif => (
                    image::DynamicImage::from(rgb).into_rgba8().into(),
                    image::ImageFormat::Gif,
                ),
                _ => (rgb.into(), image::ImageFormat::Png),
            };
            let out: image::DynamicImage = out;
            let mut bytes = std::io::Cursor::new(Vec::new());
            out.write_to(&mut bytes, kind).map_err(|e| e.to_string())?;
            Ok(bytes.into_inner())
        }
    }
}

/// `d` as a picture on white.
pub fn picture(d: &Diagram) -> Result<egui::ColorImage, String> {
    let svg = nex_umlet::export::svg(d, false);
    let tree = crate::md_images::parse_svg(svg.as_bytes())?;
    crate::md_images::rasterize_svg(&tree, SCALE)
}

/// The drawing `svg` as a PDF titled `title`: a page of its own size, or a
/// `sheet` it is fitted on.
pub fn pdf(svg: &str, title: &str, sheet: Option<&crate::print::Sheet>) -> Result<Vec<u8>, String> {
    use krilla::geom::{Size, Transform};
    let tree = crate::md_images::parse_svg(svg.as_bytes())?;
    let (w, h) = (tree.size().width(), tree.size().height());
    let (size, scale, x, y) = match sheet {
        None => ((w * POINTS, h * POINTS), POINTS, 0.0, 0.0),
        Some(s) => {
            const MARGIN: f32 = 36.0;
            let [top, left, right, bottom] = s.unprintable.map(|m| m.max(MARGIN));
            let room = (s.size.0 - left - right, s.size.1 - top - bottom);
            let scale = POINTS.min(room.0 / w).min(room.1 / h).max(0.001);
            (s.size, scale, left + (room.0 - w * scale) / 2.0, top)
        }
    };
    let mut doc = krilla::Document::new();
    doc.set_metadata(
        krilla::metadata::Metadata::new()
            .title(title.to_string())
            .creator("NotepadEX".to_string()),
    );
    let page = Size::from_wh(size.0.max(1.0), size.1.max(1.0)).ok_or("bad page size")?;
    let mut page = doc.start_page_with(krilla::page::PageSettings::new(page));
    let mut s = page.surface();
    s.push_transform(&Transform::from_row(scale, 0.0, 0.0, scale, x, y));
    let mut fonts = Fonts::new();
    group(&mut s, &tree, tree.root(), &mut fonts);
    s.pop();
    s.finish();
    page.finish();
    doc.finish().map_err(|e| format!("{e:?}"))
}

/// Draws `svg` in the box (x, y, width, height) of a page.
pub fn draw_svg(s: &mut Surface<'_>, svg: &str, (x, y, w, h): (f32, f32, f32, f32)) {
    let Ok(tree) = crate::md_images::parse_svg(svg.as_bytes()) else {
        return;
    };
    let (sx, sy) = (w / tree.size().width(), h / tree.size().height());
    s.push_transform(&krilla::geom::Transform::from_row(sx, 0.0, 0.0, sy, x, y));
    group(s, &tree, tree.root(), &mut Fonts::new());
    s.pop();
}

type Fonts = std::collections::HashMap<usvg::FontKey, Option<krilla::text::Font>>;
type Surface<'a> = krilla::surface::Surface<'a>;

fn group(s: &mut Surface<'_>, tree: &usvg::Tree, g: &usvg::Group, fonts: &mut Fonts) {
    let t = g.transform();
    s.push_transform(&krilla::geom::Transform::from_row(
        t.sx, t.ky, t.kx, t.sy, t.tx, t.ty,
    ));
    // (the clips of a diagram are boxes)
    let clip = g.clip_path().and_then(|c| {
        let b = c.root().abs_bounding_box()?;
        let r = krilla::geom::Rect::from_xywh(b.x(), b.y(), b.width(), b.height())?;
        let mut path = krilla::geom::PathBuilder::new();
        path.push_rect(r);
        path.finish()
    });
    if let Some(c) = &clip {
        s.push_clip_path(c, &krilla::paint::FillRule::NonZero);
    }
    let faint = g.opacity() != usvg::Opacity::ONE;
    if faint {
        s.push_opacity(opacity(g.opacity()));
    }
    for n in g.children() {
        match n {
            usvg::Node::Group(g) => group(s, tree, g, fonts),
            usvg::Node::Path(p) => path(s, p),
            usvg::Node::Text(t) => text(s, tree, t, fonts),
            usvg::Node::Image(i) => image(s, i),
        }
    }
    if faint {
        s.pop();
    }
    if clip.is_some() {
        s.pop();
    }
    s.pop();
}

/// A picture in the drawing, in the box it fills.
fn image(s: &mut Surface<'_>, i: &usvg::Image) {
    let (w, h) = (i.size().width(), i.size().height());
    let Some(size) = krilla::geom::Size::from_wh(w, h) else {
        return;
    };
    let picture = match i.kind() {
        usvg::ImageKind::JPEG(d) => krilla::image::Image::from_jpeg(d.clone().into(), true),
        usvg::ImageKind::PNG(d) => krilla::image::Image::from_png(d.clone().into(), true),
        usvg::ImageKind::GIF(d) => krilla::image::Image::from_gif(d.clone().into(), true),
        usvg::ImageKind::WEBP(d) => krilla::image::Image::from_webp(d.clone().into(), true),
        usvg::ImageKind::SVG(tree) => {
            group(s, tree, tree.root(), &mut Fonts::new());
            return;
        }
    };
    if let Ok(picture) = picture {
        s.draw_image(picture, size);
    }
}

fn colour(p: &usvg::Paint) -> krilla::paint::Paint {
    let c = match p {
        usvg::Paint::Color(c) => *c,
        usvg::Paint::LinearGradient(g) => {
            let t = g.transform();
            return krilla::paint::LinearGradient {
                x1: g.x1(),
                y1: g.y1(),
                x2: g.x2(),
                y2: g.y2(),
                transform: krilla::geom::Transform::from_row(t.sx, t.ky, t.kx, t.sy, t.tx, t.ty),
                spread_method: krilla::paint::SpreadMethod::Pad,
                stops: g
                    .stops()
                    .iter()
                    .map(|s| krilla::paint::Stop {
                        offset: krilla::num::NormalizedF32::new(s.offset().get())
                            .unwrap_or(krilla::num::NormalizedF32::ZERO),
                        color: krilla::color::rgb::Color::new(
                            s.color().red,
                            s.color().green,
                            s.color().blue,
                        )
                        .into(),
                        opacity: opacity(s.opacity()),
                    })
                    .collect(),
                anti_alias: true,
            }
            .into();
        }
        _ => usvg::Color::black(),
    };
    krilla::color::rgb::Color::new(c.red, c.green, c.blue).into()
}

fn opacity(o: usvg::Opacity) -> krilla::num::NormalizedF32 {
    krilla::num::NormalizedF32::new(o.get()).unwrap_or(krilla::num::NormalizedF32::ONE)
}

fn fill(f: &usvg::Fill) -> krilla::paint::Fill {
    krilla::paint::Fill {
        paint: colour(f.paint()),
        opacity: opacity(f.opacity()),
        rule: Default::default(),
    }
}

fn path(s: &mut Surface<'_>, p: &usvg::Path) {
    let mut out = krilla::geom::PathBuilder::new();
    for seg in p.data().segments() {
        use tiny_skia::PathSegment::*;
        match seg {
            MoveTo(p) => out.move_to(p.x, p.y),
            LineTo(p) => out.line_to(p.x, p.y),
            QuadTo(a, p) => out.quad_to(a.x, a.y, p.x, p.y),
            CubicTo(a, b, p) => out.cubic_to(a.x, a.y, b.x, b.y, p.x, p.y),
            Close => out.close(),
        }
    }
    let Some(out) = out.finish().filter(|_| p.is_visible()) else {
        return;
    };
    let stroke = p.stroke().map(|k| krilla::paint::Stroke {
        paint: colour(k.paint()),
        width: k.width().get(),
        opacity: opacity(k.opacity()),
        dash: k.dasharray().map(|d| krilla::paint::StrokeDash {
            array: d.to_vec(),
            offset: 0.0,
        }),
        ..Default::default()
    });
    s.set_fill(p.fill().map(fill));
    s.set_stroke(stroke);
    s.draw_path(&out);
}

fn text(s: &mut Surface<'_>, tree: &usvg::Tree, t: &usvg::Text, fonts: &mut Fonts) {
    use krilla::text::{GlyphId, KrillaGlyph};
    for span in t.layouted() {
        if let Some(u) = &span.underline {
            path(s, u);
        }
        s.set_fill(span.fill.as_ref().map(fill));
        s.set_stroke(None);
        let size = span.font_size.get();
        for run in span
            .positioned_glyphs
            .chunk_by(|a, b| a.font == b.font && a.transform().ty == b.transform().ty)
        {
            let font = fonts.entry(run[0].font).or_insert_with(|| {
                let data = tree.font(run[0].font)?;
                krilla::text::Font::new(data.data.clone().into(), data.index)
            });
            let Some(font) = font.clone() else {
                continue;
            };
            let mut string = String::new();
            let mut glyphs = Vec::new();
            for (i, g) in run.iter().enumerate() {
                let from = string.len();
                string.push_str(&g.text);
                let to_next = run
                    .get(i + 1)
                    .map_or(0.0, |n| n.transform().tx - g.transform().tx);
                glyphs.push(KrillaGlyph {
                    glyph_id: GlyphId::new(g.id.0),
                    text_range: from..string.len(),
                    x_advance: to_next / size,
                    x_offset: 0.0,
                    y_offset: 0.0,
                    y_advance: 0.0,
                    location: None,
                });
            }
            let at = run[0].transform();
            let start = krilla::geom::Point::from_xy(at.tx, at.ty);
            s.draw_glyphs(start, &glyphs, font, &string, size, false);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_format_is_what_it_says() {
        let d = nex_umlet::palettes::PALETTES[0].diagram();
        for (f, start) in [
            (Format::Svg, &b"<svg"[..]),
            (Format::Pdf, b"%PDF"),
            (Format::Png, b"\x89PNG"),
            (Format::Jpg, b"\xff\xd8\xff"),
            (Format::Gif, b"GIF8"),
            (Format::Bmp, b"BM"),
            (Format::Eps, b"%!PS-Adobe"),
        ] {
            let b = bytes(&d, f).unwrap();
            assert!(b.starts_with(start), "{f:?}");
            assert_eq!(Format::of(f.extension()), Some(f));
        }
        assert_eq!(Format::of("JPEG"), Some(Format::Jpg));
        assert_eq!(Format::of("docx"), None);
        // the pictures: white ground, something on it
        let p = image::load_from_memory(&bytes(&d, Format::Png).unwrap())
            .unwrap()
            .into_rgb8();
        assert_eq!(p.get_pixel(0, 0).0, [255; 3]);
        assert!(p.pixels().any(|p| p.0 == [0; 3]));
    }

    #[test]
    fn empty_diagrams_export_too() {
        for f in Format::ALL {
            assert!(!bytes(&Diagram::default(), f).unwrap().is_empty());
        }
    }

    #[test]
    fn fits_the_sheet() {
        let d = nex_umlet::palettes::PALETTES[0].diagram();
        let sheet = crate::print::Sheet::pdf(crate::print::Paper::A4, false);
        let svg = nex_umlet::export::svg(&d, false);
        assert!(pdf(&svg, "t", Some(&sheet)).unwrap().starts_with(b"%PDF"));
    }
}
