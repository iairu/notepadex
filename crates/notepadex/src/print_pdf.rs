//! The printed pages as a PDF: File > Export to PDF, the printers of macOS
//! and Linux (CUPS takes the PDF), and printing in the web app.
//!
//! The fonts are embedded, subset to the characters used: the editor's
//! font (Style Configurator > Default Style) for the text, the header and
//! footer fonts of Preferences > Print, and, for characters these lack,
//! NotepadEX's built-in fonts and (on the desktop) the system font of
//! each script, so that any text prints. Bold without a bold face and
//! italic are drawn as the editor draws them: thickened and slanted.

use crate::print::{Face, Measure, Page};
use krilla::color::rgb;
use krilla::geom::{PathBuilder, Point, Rect, Size, Transform};
use krilla::num::NormalizedF32;
use krilla::page::PageSettings;
use krilla::paint::{Fill, Stroke};
use krilla::text::{Font as KFont, TextDirection};
use std::collections::HashMap;
use std::sync::Arc;

/// The bytes of a font file.
pub type Blob = Arc<dyn AsRef<[u8]> + Send + Sync>;

/// A face of a font file.
#[derive(Clone)]
pub struct FontFile {
    pub data: Blob,
    pub index: u32,
    /// Variation coordinates (the weight of a variable font).
    pub coords: Vec<([u8; 4], f32)>,
    /// The face is bold or italic itself: nothing to make up.
    pub bold: bool,
    pub italic: bool,
}

impl FontFile {
    pub fn from_egui(d: &egui::FontData) -> FontFile {
        FontFile {
            data: d.font.clone(),
            index: d.index,
            coords: d
                .tweak
                .coords
                .as_ref()
                .iter()
                .map(|(t, v)| (t.to_be_bytes(), *v))
                .collect(),
            bold: false,
            italic: false,
        }
    }

    /// NotepadEX's built-in fonts, as egui has them: the monospace font
    /// first, then the proportional one and those of the symbols.
    pub fn builtin() -> Vec<FontFile> {
        let mut defs = egui::FontDefinitions::default();
        crate::symbol_fonts::add_to(&mut defs);
        ["Hack", "Ubuntu-Light", "symbols", "icons"]
            .iter()
            .filter_map(|name| defs.font_data.get(*name))
            .map(|d| FontFile {
                data: d.font.clone(),
                index: d.index,
                coords: Vec::new(),
                bold: false,
                italic: false,
            })
            .collect()
    }
}

/// The fonts asked for: the first face of each list that loads is used.
#[derive(Clone)]
pub struct FontChoice {
    pub body: Vec<FontFile>,
    pub body_bold: Option<FontFile>,
    pub header: Vec<FontFile>,
    pub footer: Vec<FontFile>,
    /// Faces for the characters the others lack, in order.
    pub fallbacks: Vec<FontFile>,
    /// Sizes in points.
    pub body_size: f32,
    pub header_size: f32,
    pub footer_size: f32,
    /// Bold and italic of the header and footer fonts.
    pub header_style: (bool, bool),
    pub footer_style: (bool, bool),
}

/// Finds a font for a character none of the chosen fonts has.
pub trait Fallback {
    fn font_for(&mut self, c: char) -> Option<FontFile>;
}

/// No more fonts than those given (the web app has no system fonts).
#[cfg(any(test, target_arch = "wasm32"))]
pub struct NoFallback;
#[cfg(any(test, target_arch = "wasm32"))]
impl Fallback for NoFallback {
    fn font_for(&mut self, _: char) -> Option<FontFile> {
        None
    }
}

struct Loaded {
    file: FontFile,
    font: KFont,
    units: f32,
    ascent: f32,
    descent: f32,
    gap: f32,
    /// Advance (in ems) of the characters looked up; None when the font
    /// has no glyph for one.
    glyphs: HashMap<char, Option<f32>>,
}

fn load(file: FontFile) -> Option<Loaded> {
    let data: krilla::Data = file.data.clone().into();
    let coords: Vec<(krilla::text::Tag, f32)> = file
        .coords
        .iter()
        .map(|(t, v)| (krilla::text::Tag::new(t), *v))
        .collect();
    let font = KFont::new_variable(data, file.index, &coords)?;
    let face = face(&file)?;
    let units = f32::from(face.units_per_em()).max(1.0);
    Some(Loaded {
        ascent: f32::from(face.ascender()),
        descent: f32::from(face.descender()),
        gap: f32::from(face.line_gap()),
        units,
        file,
        font,
        glyphs: HashMap::new(),
    })
}

pub(crate) fn face(file: &FontFile) -> Option<rustybuzz::ttf_parser::Face<'_>> {
    let mut face = rustybuzz::ttf_parser::Face::parse((*file.data).as_ref(), file.index).ok()?;
    for (tag, value) in &file.coords {
        face.set_variation(rustybuzz::ttf_parser::Tag::from_bytes(tag), *value);
    }
    Some(face)
}

impl Loaded {
    fn advance(&mut self, c: char) -> Option<f32> {
        if let Some(a) = self.glyphs.get(&c) {
            return *a;
        }
        let a = face(&self.file).and_then(|f| {
            let g = f.glyph_index(c)?;
            Some(f32::from(f.glyph_hor_advance(g).unwrap_or(0)) / self.units)
        });
        // zero-width characters need no glyph of their own
        let a = a.or_else(|| {
            matches!(c, '\u{200b}'..='\u{200f}' | '\u{fe00}'..='\u{fe0f}' | '\u{feff}')
                .then_some(0.0)
        });
        self.glyphs.insert(c, a);
        a
    }
}

/// The fonts of a document being written, and how wide they draw text.
pub struct Fonts {
    loaded: Vec<Loaded>,
    /// For each face: the fonts tried, in order; the first is its own.
    chains: HashMap<Face, Vec<usize>>,
    /// Fonts found for characters the chains lacked, tried after them.
    extra: Vec<usize>,
    sizes: HashMap<Face, f32>,
    /// Faces drawn thicker or slanted (no bold or italic face of their own).
    fake_bold: HashMap<Face, bool>,
    fake_italic: HashMap<Face, bool>,
    picked: HashMap<(Face, char), (usize, f32)>,
    fallback: Box<dyn Fallback + Send>,
    /// Characters a fallback was looked for already.
    asked: std::collections::HashSet<char>,
}

impl Fonts {
    pub fn new(choice: FontChoice, fallback: Box<dyn Fallback + Send>) -> Option<Fonts> {
        let mut loaded: Vec<Loaded> = Vec::new();
        let first = |list: &[FontFile], loaded: &mut Vec<Loaded>| -> Option<usize> {
            for f in list {
                if let Some(l) = load(f.clone()) {
                    loaded.push(l);
                    return Some(loaded.len() - 1);
                }
            }
            None
        };
        let mut fallbacks: Vec<usize> = Vec::new();
        for f in &choice.fallbacks {
            if let Some(l) = load(f.clone()) {
                loaded.push(l);
                fallbacks.push(loaded.len() - 1);
            }
        }
        let body = first(&choice.body, &mut loaded).or(fallbacks.first().copied())?;
        let bold = choice
            .body_bold
            .as_ref()
            .and_then(|b| first(std::slice::from_ref(b), &mut loaded));
        let header = first(&choice.header, &mut loaded).unwrap_or(body);
        let footer = first(&choice.footer, &mut loaded).unwrap_or(body);
        let chain = |own: usize| {
            let mut c = vec![own];
            c.extend(fallbacks.iter().copied().filter(|f| *f != own));
            c
        };
        let mut chains = HashMap::new();
        let mut sizes = HashMap::new();
        let mut fake_bold = HashMap::new();
        let mut fake_italic = HashMap::new();
        for b in [false, true] {
            for i in [false, true] {
                let face = Face::Body { bold: b, italic: i };
                let own = if b { bold.unwrap_or(body) } else { body };
                chains.insert(face, chain(own));
                sizes.insert(face, choice.body_size);
                fake_bold.insert(face, b && !loaded[own].file.bold);
                fake_italic.insert(face, i && !loaded[own].file.italic);
            }
        }
        for (face, own, size, (b, i)) in [
            (
                Face::Header,
                header,
                choice.header_size,
                choice.header_style,
            ),
            (
                Face::Footer,
                footer,
                choice.footer_size,
                choice.footer_style,
            ),
        ] {
            chains.insert(face, chain(own));
            sizes.insert(face, size);
            fake_bold.insert(face, b && !loaded[own].file.bold);
            fake_italic.insert(face, i && !loaded[own].file.italic);
        }
        Some(Fonts {
            loaded,
            chains,
            extra: Vec::new(),
            sizes,
            fake_bold,
            fake_italic,
            picked: HashMap::new(),
            fallback,
            asked: Default::default(),
        })
    }

    fn size(&self, face: Face) -> f32 {
        self.sizes.get(&face).copied().unwrap_or(10.0)
    }

    /// The font that draws `c` in `face`, and its advance in ems.
    fn pick(&mut self, face: Face, c: char) -> (usize, f32) {
        if let Some(p) = self.picked.get(&(face, c)) {
            return *p;
        }
        let chain = self.chains.get(&face).cloned().unwrap_or_default();
        let mut found = None;
        for &i in chain.iter().chain(self.extra.clone().iter()) {
            if let Some(a) = self.loaded[i].advance(c) {
                found = Some((i, a));
                break;
            }
        }
        if found.is_none() && !c.is_control() && self.asked.insert(c) {
            if let Some(file) = self.fallback.font_for(c) {
                if let Some(mut l) = load(file) {
                    if let Some(a) = l.advance(c) {
                        self.loaded.push(l);
                        let i = self.loaded.len() - 1;
                        self.extra.push(i);
                        found = Some((i, a));
                    }
                }
            }
        }
        // none has it: the font's own "missing" box
        let p = found.unwrap_or_else(|| {
            let own = chain.first().copied().unwrap_or(0);
            let a = self.loaded[own]
                .advance('\u{fffd}')
                .or_else(|| self.loaded[own].advance('?'))
                .unwrap_or(0.5);
            (own, a)
        });
        self.picked.insert((face, c), p);
        p
    }

    fn own(&self, face: Face) -> &Loaded {
        let i = self
            .chains
            .get(&face)
            .and_then(|c| c.first())
            .copied()
            .unwrap_or(0);
        &self.loaded[i]
    }
}

impl Measure for Fonts {
    fn width(&mut self, face: Face, text: &str) -> f32 {
        let size = self.size(face);
        text.chars().map(|c| self.pick(face, c).1 * size).sum()
    }

    fn line_height(&mut self, face: Face) -> f32 {
        let l = self.own(face);
        (l.ascent - l.descent + l.gap.max(0.0)) / l.units * self.size(face)
    }

    fn ascent(&mut self, face: Face) -> f32 {
        let l = self.own(face);
        l.ascent / l.units * self.size(face)
    }
}

fn colour(c: egui::Color32) -> rgb::Color {
    rgb::Color::new(c.r(), c.g(), c.b())
}

fn fill(c: egui::Color32) -> Fill {
    Fill {
        paint: colour(c).into(),
        opacity: NormalizedF32::ONE,
        rule: Default::default(),
    }
}

fn rect(surface: &mut krilla::surface::Surface<'_>, x: f32, y: f32, w: f32, h: f32) {
    if let Some(r) = Rect::from_xywh(x, y, w.max(0.01), h.max(0.01)) {
        let mut pb = PathBuilder::new();
        pb.push_rect(r);
        if let Some(path) = pb.finish() {
            surface.draw_path(&path);
        }
    }
}

/// Writes `pages` of a sheet `size` (points) as a PDF titled `title`.
pub fn write(
    title: &str,
    size: (f32, f32),
    pages: &[Page],
    fonts: &mut Fonts,
) -> Result<Vec<u8>, String> {
    let mut doc = krilla::Document::new();
    doc.set_metadata(
        krilla::metadata::Metadata::new()
            .title(title.to_string())
            .creator("NotepadEX".to_string()),
    );
    let settings = || Size::from_wh(size.0.max(1.0), size.1.max(1.0)).map(PageSettings::new);
    let empty = [Page {
        number: 1,
        ..Default::default()
    }];
    let pages = if pages.is_empty() { &empty[..] } else { pages };
    for page in pages {
        let mut p = doc.start_page_with(settings().ok_or("bad page size")?);
        let mut s = p.surface();
        for (x, y, w, h, c) in &page.fills {
            s.set_stroke(None);
            s.set_fill(Some(fill(*c)));
            rect(&mut s, *x, *y, *w, *h);
        }
        for (x1, y, x2) in &page.rules {
            s.set_stroke(None);
            s.set_fill(Some(fill(egui::Color32::BLACK)));
            rect(&mut s, *x1, *y - 0.25, x2 - x1, 0.5);
        }
        for t in &page.texts {
            let size = fonts.size(t.face);
            let bold = fonts.fake_bold.get(&t.face).copied().unwrap_or(false);
            let italic = fonts.fake_italic.get(&t.face).copied().unwrap_or(false);
            s.set_fill(Some(fill(t.colour)));
            s.set_stroke(bold.then(|| Stroke {
                paint: colour(t.colour).into(),
                width: size * 0.04,
                ..Default::default()
            }));
            if italic {
                // slanted about the baseline, as egui slants italic
                s.push_transform(&Transform::from_row(1.0, 0.0, -0.2, 1.0, 0.2 * t.y, 0.0));
            }
            // pieces of the text that one font draws
            let mut x = t.x;
            let mut piece = String::new();
            let mut piece_font = None;
            let mut piece_x = x;
            let chars: Vec<char> = t.text.chars().collect();
            for (k, c) in chars.iter().enumerate() {
                let (font, adv) = fonts.pick(t.face, *c);
                if piece_font != Some(font) {
                    if let Some(f) = piece_font {
                        if !piece.trim().is_empty() {
                            let kf = fonts.loaded[f].font.clone();
                            s.draw_text(
                                Point::from_xy(piece_x, t.y),
                                kf,
                                size,
                                &piece,
                                false,
                                TextDirection::Auto,
                            );
                        }
                    }
                    piece.clear();
                    piece_font = Some(font);
                    piece_x = x;
                }
                piece.push(*c);
                x += adv * size;
                if k + 1 == chars.len() && !piece.trim().is_empty() {
                    let kf = fonts.loaded[font].font.clone();
                    s.draw_text(
                        Point::from_xy(piece_x, t.y),
                        kf,
                        size,
                        &piece,
                        false,
                        TextDirection::Auto,
                    );
                }
            }
            if italic {
                s.pop();
            }
            if t.underline {
                s.set_stroke(None);
                rect(&mut s, t.x, t.y + size * 0.1, x - t.x, size * 0.06);
            }
        }
        s.finish();
        p.finish();
    }
    doc.finish().map_err(|e| format!("{e:?}"))
}

/// The system's fonts for scripts NotepadEX's fonts lack (CJK, Arabic,
/// Indic, ...), looked up as the editor finds them.
#[cfg(not(target_arch = "wasm32"))]
pub mod system {
    use super::{Fallback, FontFile};
    use fontique::{FontStyle, FontWeight, FontWidth};

    pub struct System {
        collection: fontique::Collection,
        tried: std::collections::HashSet<[u8; 4]>,
    }

    impl System {
        pub fn new() -> System {
            System {
                collection: fontique::Collection::new(fontique::CollectionOptions {
                    shared: false,
                    system_fonts: true,
                }),
                tried: Default::default(),
            }
        }

        /// A face of the installed family `name` (bold, italic), or None.
        pub fn family(&mut self, name: &str, bold: bool, italic: bool) -> Option<FontFile> {
            let info = self.collection.family_by_name(name)?;
            let weight = if bold {
                FontWeight::BOLD
            } else {
                FontWeight::NORMAL
            };
            let style = if italic {
                FontStyle::Italic
            } else {
                FontStyle::Normal
            };
            let font = info.match_font(FontWidth::NORMAL, style, weight, true)?;
            let blob = font.load(None)?;
            let synthesis = font.synthesis(font.width(), style, weight);
            let coords = synthesis
                .variation_settings()
                .map(|(t, v)| (t.to_bytes(), v))
                .collect();
            let data: super::Blob = std::sync::Arc::new(blob.data().to_vec());
            Some(FontFile {
                data,
                index: font.index(),
                coords,
                bold: bold && !synthesis.embolden(),
                italic: italic && synthesis.skew().is_none(),
            })
        }

        /// The first of `names` that is installed, else the system's sans
        /// serif font.
        pub fn first(&mut self, names: &[&str], bold: bool, italic: bool) -> Vec<FontFile> {
            let mut out = Vec::new();
            for n in names {
                if let Some(f) = self.family(n, bold, italic) {
                    out.push(f);
                    break;
                }
            }
            for generic in [fontique::GenericFamily::SansSerif] {
                let ids: Vec<_> = self.collection.generic_families(generic).collect();
                for id in ids {
                    let Some(name) = self.collection.family_name(id).map(str::to_string) else {
                        continue;
                    };
                    if let Some(f) = self.family(&name, bold, italic) {
                        out.push(f);
                        break;
                    }
                }
            }
            out
        }
    }

    impl Default for System {
        fn default() -> Self {
            System::new()
        }
    }

    /// The ISO 15924 tag of the script `c` is written in.
    fn script(c: char) -> [u8; 4] {
        let mut b = rustybuzz::UnicodeBuffer::new();
        b.push_str(c.encode_utf8(&mut [0; 4]));
        b.guess_segment_properties();
        b.script().tag().to_bytes()
    }

    impl Fallback for System {
        fn font_for(&mut self, c: char) -> Option<FontFile> {
            let tag = script(c);
            if !self.tried.insert(tag) && tag != *b"Zyyy" {
                return None;
            }
            let key = fontique::FallbackKey::new(fontique::Script::from_bytes(tag), None);
            let ids: Vec<_> = self.collection.fallback_families(key).collect();
            for id in ids {
                let Some(family) = self.collection.family(id) else {
                    continue;
                };
                for font in family.fonts() {
                    let Some(blob) = font.load(None) else {
                        continue;
                    };
                    let file = FontFile {
                        data: std::sync::Arc::new(blob.data().to_vec()),
                        index: font.index(),
                        coords: Vec::new(),
                        bold: false,
                        italic: false,
                    };
                    let has = super::face(&file).is_some_and(|f| f.glyph_index(c).is_some());
                    if has {
                        return Some(file);
                    }
                    break;
                }
            }
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::print::{layout, plain_lines, Options, PageRanges, Paper, Sheet};

    fn fonts() -> Fonts {
        let builtin = FontFile::builtin();
        Fonts::new(
            FontChoice {
                body: vec![builtin[0].clone()],
                body_bold: None,
                header: vec![builtin[1].clone()],
                footer: vec![builtin[1].clone()],
                fallbacks: builtin,
                body_size: 10.0,
                header_size: 9.0,
                footer_size: 9.0,
                header_style: (false, false),
                footer_style: (true, false),
            },
            Box::new(NoFallback),
        )
        .unwrap()
    }

    #[test]
    fn monospace_widths() {
        let mut f = fonts();
        let body = Face::Body {
            bold: false,
            italic: false,
        };
        let w = f.width(body, "abc");
        // Hack: 0.602 em a character
        assert!((w - 3.0 * 6.02).abs() < 0.1, "{w}");
        assert!(f.line_height(body) > 10.0);
        assert!(f.ascent(body) > 7.0);
        // a character Hack lacks comes from another of the fonts
        assert!(f.width(body, "😀") > 0.0);
    }

    #[test]
    fn writes_a_pdf_with_its_pages() {
        let mut f = fonts();
        let o = Options {
            line_numbers: true,
            footer: [
                String::new(),
                format!("Page {}", crate::print::PAGE),
                String::new(),
            ],
            ..Default::default()
        };
        let text = (1..=200)
            .map(|i| format!("line {i}\tx"))
            .collect::<Vec<_>>()
            .join("\n");
        let sheet = Sheet::pdf(Paper::A4, false);
        let pages = layout(
            &plain_lines(&text, egui::Color32::BLACK, 1),
            &o,
            &sheet,
            &PageRanges::default(),
            &mut f,
        );
        assert!(pages.len() >= 3);
        let pdf = write("t.txt", sheet.size, &pages, &mut f).unwrap();
        assert!(pdf.starts_with(b"%PDF-"));
        // hayro, the PDF viewer, reads it back with its pages
        let doc = hayro::hayro_syntax::Pdf::new(pdf).unwrap();
        assert_eq!(doc.pages().len(), pages.len());
    }
}
