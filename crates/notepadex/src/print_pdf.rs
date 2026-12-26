//! The printed pages as a PDF: File > Export to PDF, the printers of macOS
//! and Linux (CUPS takes the PDF), and printing in the web app.
//!
//! The fonts are embedded, subset to the characters used: the editor's
//! font (Style Configurator > Default Style) for the text, the header and
//! footer fonts of Preferences > Print, and, for characters these lack,
//! NotepadEX's built-in fonts and (on the desktop) the system font of
//! each script, so that any text prints. Bold without a bold face and
//! italic are drawn as the editor draws them: thickened and slanted.

use crate::print::{Face, Goal, Mark, Measure, Page, Picture};
use crate::print_setup::{Laid, Setup, Standard};
use krilla::annotation::{Annotation, LinkAnnotation, Target};
use krilla::blend::BlendMode;
use krilla::color::rgb;
use krilla::configure::{Archival, ConfigurationBuilder, PdfVersion};
use krilla::destination::XyzDestination;
use krilla::geom::{PathBuilder, Point, Rect, Size, Transform};
use krilla::num::NormalizedF32;
use krilla::outline::{Outline, OutlineNode};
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
    /// The font of formatted text: regular, bold, italic, both. An empty
    /// list for none of its own.
    pub prose: [Vec<FontFile>; 4],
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

/// NotepadEX's own proportional font among the `fallbacks`, the second one.
fn fallbacks_prose(fallbacks: &[usize], body: usize) -> usize {
    fallbacks.get(1).copied().unwrap_or(body)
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
        // (a style that the font lacks is made of its regular face)
        let regular = first(&choice.prose[0], &mut loaded)
            .unwrap_or_else(|| fallbacks_prose(&fallbacks, body));
        for (n, (b, i)) in [(false, false), (true, false), (false, true), (true, true)]
            .into_iter()
            .enumerate()
        {
            let own = match n {
                0 => regular,
                n => first(&choice.prose[n], &mut loaded).unwrap_or(regular),
            };
            let face = Face::Prose { bold: b, italic: i };
            chains.insert(face, chain(own));
            sizes.insert(face, choice.body_size);
            fake_bold.insert(face, b && !loaded[own].file.bold);
            fake_italic.insert(face, i && !loaded[own].file.italic);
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

    /// How wide `text` is in `size` points.
    pub fn width_at(&mut self, face: Face, text: &str, size: f32) -> f32 {
        text.chars().map(|c| self.pick(face, c).1 * size).sum()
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

/// What a PDF says about itself.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Info {
    pub title: String,
    pub author: String,
    pub subject: String,
    /// Separated by commas.
    pub keywords: String,
    pub language: Option<String>,
    /// Year, month, day, hour, minute and second (UTC).
    pub date: Option<[u16; 6]>,
}

impl Info {
    fn metadata(&self) -> krilla::metadata::Metadata {
        let mut m = krilla::metadata::Metadata::new().creator("NotepadEX".to_string());
        let given = |s: &str| Some(s.trim().to_string()).filter(|s| !s.is_empty());
        if let Some(t) = given(&self.title) {
            m = m.title(t);
        }
        if let Some(a) = given(&self.author) {
            m = m.authors(vec![a]);
        }
        if let Some(s) = given(&self.subject) {
            m = m.description(s);
        }
        let keywords: Vec<String> = self.keywords.split(',').filter_map(given).collect();
        if !keywords.is_empty() {
            m = m.keywords(keywords);
        }
        if let Some(l) = &self.language {
            m = m.language(l.clone());
        }
        if let Some([y, mo, d, h, mi, s]) = self.date {
            let date = krilla::metadata::DateTime::new(y)
                .month(mo as u8)
                .day(d as u8)
                .hour(h as u8)
                .minute(mi as u8)
                .second(s as u8)
                .utc_offset_hour(0)
                .utc_offset_minute(0);
            m = m.creation_date(date);
        }
        m
    }
}

/// The settings of the PDF that `setup` asks for.
fn settings(setup: &Setup) -> Result<krilla::SerializeSettings, String> {
    let kind = ConfigurationBuilder::new();
    let kind = match setup.standard {
        Standard::Pdf14 => kind.with_version(PdfVersion::Pdf14),
        Standard::Pdf17 => kind.with_version(PdfVersion::Pdf17),
        Standard::Pdf20 => kind.with_version(PdfVersion::Pdf20),
        Standard::A2b => kind.with_archival_validator(Archival::A2_B),
        Standard::A3b => kind.with_archival_validator(Archival::A3_B),
    };
    Ok(krilla::SerializeSettings {
        compress_content_streams: setup.compress,
        configuration: kind.finish().map_err(|e| format!("{e:?}"))?,
        enable_tagging: false,
        ..Default::default()
    })
}

fn failed(e: krilla::error::KrillaError, setup: &Setup) -> String {
    use krilla::configure::ValidationError as V;
    use krilla::error::KrillaError;
    let KrillaError::Validation(why) = &e else {
        return format!("The PDF could not be written: {e}");
    };
    let what = match why.first().map(|(v, _)| v) {
        Some(V::ContainsNotDefGlyph(_, _, text)) => {
            format!("none of the fonts has a character of \"{}\"", text.trim())
        }
        Some(V::RestrictedLicense(_)) => "a font does not let itself be embedded".into(),
        Some(V::UnicodePrivateArea(..) | V::InvalidCodepointMapping(..)) => {
            "it has characters without a meaning of their own, such as icons".into()
        }
        _ => format!("{e}"),
    };
    let standards = Standard::ALL.iter().find(|(s, _)| *s == setup.standard);
    let name = standards.map_or("a PDF", |(_, name)| name);
    format!("This cannot be saved as {name}: {what}. Choose another PDF version.")
}

/// Where `cell` is on its sheet; `size` is that of its page.
fn place(cell: &crate::print_setup::Cell, size: (f32, f32)) -> Transform {
    let s = cell.scale;
    if cell.turned {
        Transform::from_row(0.0, s, -s, 0.0, cell.x + size.1 * s, cell.y)
    } else {
        Transform::from_row(s, 0.0, 0.0, s, cell.x, cell.y)
    }
}

/// Where the point is on the sheet.
fn onto(t: &Transform, x: f32, y: f32) -> (f32, f32) {
    (
        t.sx() * x + t.kx() * y + t.tx(),
        t.ky() * x + t.sy() * y + t.ty(),
    )
}

/// The addresses a PDF may lead to: nothing on the writer's computer.
fn outside(url: &str) -> bool {
    let scheme = url.split_once(':').map(|(s, _)| s.to_ascii_lowercase());
    scheme.is_some_and(|s| matches!(s.as_str(), "http" | "https" | "mailto" | "tel" | "ftp"))
}

/// The headings `marks` as a tree, each under the last of a higher level.
fn outline(marks: &[(Mark, XyzDestination)]) -> Vec<OutlineNode> {
    let mut out = Vec::new();
    let mut at = 0;
    while at < marks.len() {
        let (mark, goal) = &marks[at];
        let inside = marks[at + 1..].iter();
        let n = inside.take_while(|(m, _)| m.level > mark.level).count();
        let mut node = OutlineNode::new(mark.text.clone(), goal.clone()).with_open(mark.level < 3);
        for child in outline(&marks[at + 1..at + 1 + n]) {
            node.push_child(child);
        }
        out.push(node);
        at += n + 1;
    }
    out
}

/// Writes the `sheets` with their `pages`, whose size is `size` (points), as
/// a PDF.
pub fn write(
    info: &Info,
    setup: &Setup,
    size: (f32, f32),
    pages: &[Page],
    sheets: &[Laid],
    fonts: &mut Fonts,
) -> Result<Vec<u8>, String> {
    write_sized(info, setup, &|_| size, pages, sheets, fonts)
}

/// [`write`] for pages that each have a size.
pub fn write_sized(
    info: &Info,
    setup: &Setup,
    sizes: &dyn Fn(usize) -> (f32, f32),
    pages: &[Page],
    sheets: &[Laid],
    fonts: &mut Fonts,
) -> Result<Vec<u8>, String> {
    let mut doc = krilla::Document::new_with(settings(setup)?);
    doc.set_metadata(info.metadata());
    // where the headings and the goals of links are
    let mut goals = HashMap::new();
    let mut marks = Vec::new();
    for (i, sheet) in sheets.iter().enumerate() {
        for cell in &sheet.cells {
            let t = place(cell, sizes(cell.page));
            let Some(page) = pages.get(cell.page) else {
                continue;
            };
            let goal = |y: f32| {
                let (x, y) = onto(&t, 0.0, y);
                XyzDestination::new(i, Point::from_xy(x, y))
            };
            for (name, y) in &page.places {
                goals.entry(name.clone()).or_insert_with(|| goal(*y));
            }
            let found = page.marks.iter();
            marks.extend(found.map(|m| (cell.page, m.clone(), goal(m.y))));
        }
    }
    let mut pictures = HashMap::new();
    for sheet in sheets {
        let (w, h) = (sheet.size.0.max(1.0), sheet.size.1.max(1.0));
        let page_size = Size::from_wh(w, h).ok_or("The paper has no size")?;
        let mut p = doc.start_page_with(PageSettings::new(page_size));
        let mut s = p.surface();
        let coloured = sheet
            .cells
            .iter()
            .filter_map(|c| pages.get(c.page))
            .any(|p| !p.pictures.is_empty());
        let grey = setup.grey && coloured;
        if grey {
            s.set_fill(Some(fill(egui::Color32::WHITE)));
            rect(&mut s, 0.0, 0.0, w, h);
        }
        for cell in &sheet.cells {
            if let Some(page) = pages.get(cell.page) {
                s.push_transform(&place(cell, sizes(cell.page)));
                draw(&mut s, page, fonts, setup, &mut pictures);
                s.pop();
            }
        }
        if grey {
            // the pictures lose their colours too
            s.push_blend_mode(BlendMode::Saturation);
            s.set_stroke(None);
            s.set_fill(Some(fill(egui::Color32::WHITE)));
            rect(&mut s, 0.0, 0.0, w, h);
            s.pop();
        }
        let first = sheet.cells.first().map_or(0, |c| c.page + 1);
        stamp(&mut s, sheet, sizes, setup, None, first, fonts);
        s.finish();
        if setup.links {
            for cell in &sheet.cells {
                let t = place(cell, sizes(cell.page));
                let links = pages.get(cell.page).map(|p| &p.links[..]);
                for (x, y, w, h, goal) in links.unwrap_or_default() {
                    let target = match goal {
                        Goal::Web(url) if outside(url) => {
                            Target::Action(krilla::action::LinkAction::new(url.clone()).into())
                        }
                        Goal::Place(name) => match goals.get(name) {
                            Some(goal) => Target::Destination(goal.clone().into()),
                            None => continue,
                        },
                        Goal::Web(_) => continue,
                    };
                    let (a, b) = (onto(&t, *x, *y), onto(&t, x + w, y + h));
                    let (left, right) = (a.0.min(b.0), a.0.max(b.0));
                    let (top, bottom) = (a.1.min(b.1), a.1.max(b.1));
                    if let Some(r) = Rect::from_ltrb(left, top, right, bottom) {
                        p.add_annotation(Annotation::new_link(
                            LinkAnnotation::new(r, target),
                            None,
                        ));
                    }
                }
            }
        }
        p.finish();
    }
    if setup.bookmarks && !marks.is_empty() {
        // (in the order of the document, also in a booklet)
        marks.sort_by_key(|(page, _, _)| *page);
        let marks: Vec<_> = marks.into_iter().map(|(_, m, g)| (m, g)).collect();
        let mut o = Outline::new();
        for node in outline(&marks) {
            o.push_child(node);
        }
        doc.set_outline(o);
    }
    doc.finish().map_err(|e| failed(e, setup))
}

type Surface<'a> = krilla::surface::Surface<'a>;
type Pictures = HashMap<usize, Option<krilla::image::Image>>;

/// Draws a page.
fn draw(s: &mut Surface<'_>, page: &Page, fonts: &mut Fonts, setup: &Setup, known: &mut Pictures) {
    s.set_stroke(None);
    for (x, y, w, h, c) in &page.fills {
        s.set_fill(Some(fill(*c)));
        rect(s, *x, *y, *w, *h);
    }
    for (x1, y, x2) in &page.rules {
        s.set_fill(Some(fill(egui::Color32::BLACK)));
        rect(s, *x1, *y - 0.25, x2 - x1, 0.5);
    }
    for (x, y, w, h, picture) in &page.pictures {
        match picture {
            Picture::Png(bytes) => {
                let id = Arc::as_ptr(bytes) as usize;
                let image = known.entry(id).or_insert_with(|| {
                    let data: Arc<dyn AsRef<[u8]> + Send + Sync> = bytes.clone();
                    krilla::image::Image::from_png(data.into(), !setup.standard.archive()).ok()
                });
                if let (Some(image), Some(size)) = (image.clone(), Size::from_wh(*w, *h)) {
                    s.push_transform(&Transform::from_translate(*x, *y));
                    s.draw_image(image, size);
                    s.pop();
                }
            }
            Picture::Svg(svg) => crate::umlet::draw_svg(s, svg, (*x, *y, *w, *h)),
        }
    }
    for t in &page.texts {
        write_text(s, t, fonts);
    }
}

/// What is over the pages of a sheet: lines around them, the watermark, and
/// the page's number, which is drawn here for a PDF only (`numbered`: how
/// many sheets there are).
fn stamp(
    s: &mut Surface<'_>,
    sheet: &Laid,
    sizes: &dyn Fn(usize) -> (f32, f32),
    setup: &Setup,
    numbered: Option<usize>,
    number: usize,
    fonts: &mut Fonts,
) {
    let bold = Face::Prose {
        bold: true,
        italic: false,
    };
    let plain = Face::Prose {
        bold: false,
        italic: false,
    };
    let text = |text: String, face, size, colour| crate::print::Text {
        x: 0.0,
        y: 0.0,
        text,
        colour,
        face,
        underline: false,
        strike: false,
        size: Some(size),
    };
    let words = setup.watermark.trim();
    for cell in &sheet.cells {
        let (w, h) = sizes(cell.page);
        let (w, h) = if cell.turned { (h, w) } else { (w, h) };
        let (w, h) = (w * cell.scale, h * cell.scale);
        if setup.frames && setup.each_sheet() > 1 {
            s.set_stroke(None);
            s.set_fill(Some(fill(egui::Color32::from_gray(0xa0))));
            for (x, y, w, h) in [
                (cell.x, cell.y, w, 0.5),
                (cell.x, cell.y + h, w + 0.5, 0.5),
                (cell.x, cell.y, 0.5, h),
                (cell.x + w, cell.y, 0.5, h),
            ] {
                rect(s, x, y, w, h);
            }
        }
        if !words.is_empty() {
            let across = w.hypot(h);
            let one = fonts.width_at(bold, words, 1.0).max(0.01);
            let size = (across * 0.7 / one).min(across * 0.16);
            let (sin, cos) = (-h / across, w / across);
            // turned about the middle of the page, along its diagonal
            let (mx, my) = (cell.x + w / 2.0, cell.y + h / 2.0);
            s.push_transform(&Transform::from_row(cos, sin, -sin, cos, mx, my));
            s.push_opacity(NormalizedF32::new(0.16).unwrap_or(NormalizedF32::ONE));
            let mut t = text(
                words.to_string(),
                bold,
                size,
                egui::Color32::from_gray(0x50),
            );
            (t.x, t.y) = (-one * size / 2.0, size * 0.35);
            write_text(s, &t, fonts);
            s.pop();
            s.pop();
        }
    }
    if let Some(all) = numbered.filter(|_| setup.page_numbers) {
        let size = 9.0;
        let mut t = text(
            format!("{number} / {all}"),
            plain,
            size,
            egui::Color32::BLACK,
        );
        let wide = fonts.width_at(plain, &t.text, size);
        (t.x, t.y) = ((sheet.size.0 - wide) / 2.0, sheet.size.1 - 18.0);
        write_text(s, &t, fonts);
    }
}

/// What goes over the `sheets` of a PDF that is printed (its frames, its
/// watermark, its page numbers), as a PDF of as many pages; None when there
/// is nothing.
pub fn stamps(
    sheets: &[Laid],
    sizes: &dyn Fn(usize) -> (f32, f32),
    setup: &Setup,
    fonts: &mut Fonts,
) -> Result<Option<Vec<u8>>, String> {
    let frames = setup.frames && setup.each_sheet() > 1;
    if !frames && !setup.page_numbers && setup.watermark.trim().is_empty() {
        return Ok(None);
    }
    let mut doc = krilla::Document::new();
    for (i, sheet) in sheets.iter().enumerate() {
        let size = Size::from_wh(sheet.size.0.max(1.0), sheet.size.1.max(1.0));
        let size = size.ok_or("The paper has no size")?;
        let mut p = doc.start_page_with(PageSettings::new(size));
        let mut s = p.surface();
        stamp(
            &mut s,
            sheet,
            sizes,
            setup,
            Some(sheets.len()),
            i + 1,
            fonts,
        );
        s.finish();
        p.finish();
    }
    doc.finish().map(Some).map_err(|e| e.to_string())
}

fn write_text(s: &mut Surface<'_>, t: &crate::print::Text, fonts: &mut Fonts) {
    let size = t.size.unwrap_or_else(|| fonts.size(t.face));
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
    let mut show = |fonts: &Fonts, font: Option<usize>, piece: &mut String, x: f32| {
        if let Some(f) = font.filter(|_| !piece.trim().is_empty()) {
            let kf = fonts.loaded[f].font.clone();
            let at = Point::from_xy(x, t.y);
            s.draw_text(at, kf, size, piece, false, TextDirection::Auto);
        }
        piece.clear();
    };
    for c in t.text.chars() {
        let (font, adv) = fonts.pick(t.face, c);
        if piece_font != Some(font) {
            show(fonts, piece_font, &mut piece, piece_x);
            piece_font = Some(font);
            piece_x = x;
        }
        piece.push(c);
        x += adv * size;
    }
    show(fonts, piece_font, &mut piece, piece_x);
    if italic {
        s.pop();
    }
    s.set_stroke(None);
    if t.underline {
        rect(s, t.x, t.y + size * 0.1, x - t.x, size * 0.06);
    }
    if t.strike {
        rect(s, t.x, t.y - size * 0.3, x - t.x, size * 0.06);
    }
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
    use crate::print_setup::{arrange, chosen};

    pub fn fonts() -> Fonts {
        let builtin = FontFile::builtin();
        Fonts::new(
            FontChoice {
                body: vec![builtin[0].clone()],
                body_bold: None,
                header: vec![builtin[1].clone()],
                footer: vec![builtin[1].clone()],
                prose: Default::default(),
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
        let setup = Setup::default();
        let order = chosen(pages.len(), &PageRanges::default(), &setup);
        let sheets = arrange(&order, &|_| sheet.size, Some(&sheet), &setup, true);
        let info = Info {
            title: "t.txt".into(),
            ..Info::default()
        };
        let pdf = write(&info, &setup, sheet.size, &pages, &sheets, &mut f).unwrap();
        assert!(pdf.starts_with(b"%PDF-"));
        // hayro, the PDF viewer, reads it back with its pages
        let doc = hayro::hayro_syntax::Pdf::new(pdf).unwrap();
        assert_eq!(doc.pages().len(), pages.len());
    }
}
