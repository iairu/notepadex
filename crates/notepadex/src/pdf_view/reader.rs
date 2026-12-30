//! Reading a PDF and working out changes to it. All that touches the file's
//! contents is asked of a [`PdfReader`], which is another process on the
//! desktop (crate::apart): [`Opened`] is the file there, [`Doc`] what the
//! viewer has of it here.

use super::change::{self, By};
use super::content::{self, Entry, Extras, Field, Goal, Note, Places};
use super::draw::{self, Drawing};
use super::look::{self, Lacking, Markup, Rgb};
use super::pages::{self, Order};
use super::paint::Painters;
pub use super::paint::Wanted;
use super::retext::{self, Line, NewLine, Things};
use super::{Glyph, PageText, MAX_SIDE};
use crate::apart::PdfReader;
use crate::print_pdf::FontFile;
use egui::{pos2, vec2, Pos2, Rect};
use hayro::hayro_interpret::font::GlyphRun;
use hayro::hayro_interpret::{
    interpret_page, BlendMode, ClipPath, Context, Device, DrawMode, DrawProps, Image,
    ImageDrawProps, InterpreterCache, InterpreterSettings, SoftMask, TransformExt,
};
use hayro::hayro_syntax::object::ObjectIdentifier;
use hayro::hayro_syntax::Pdf;
use hayro::kurbo::{BezPath, Point};
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Arc;
use std::time::Duration;

/// The longest a page may take to be drawn.
const DRAWING: Duration = Duration::from_secs(60);
/// The longest anything else may take: the window waits for it.
const READING: Duration = Duration::from_secs(10);

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum Ask {
    Text(usize),
    Page(Wanted),
    Extras(usize),
    /// The lines and pictures of a page that can be changed.
    Things(usize),
    /// What has to go to the end of the file for a change.
    Change {
        change: Box<Change>,
        by: By,
        /// The fonts that come with it.
        fonts: Vec<Font>,
    },
    /// The file as it is printed. What comes with it, a PDF or nothing, goes
    /// over its pages.
    Arrange(super::arrange::Plan),
    /// These pages as a file of their own. None: all, and nothing that earlier
    /// changes left.
    Extract(Option<Vec<usize>>),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum Answer {
    Failed(String),
    /// Each character, where it is, and which of [`BETWEEN`] comes before.
    Text(Vec<(String, Rect, u8)>),
    /// The pixels come with it.
    Page,
    Extras(Extras),
    Changed {
        added: String,
        /// What needs a font.
        lacking: Lacking,
    },
    /// The bytes are the PDF.
    Arranged,
    Things(Things),
}

/// A change to the file, as [`change`] makes it.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum Change {
    Mark {
        kind: Markup,
        places: Vec<(usize, Vec<Rect>)>,
        colour: Rgb,
        words: String,
    },
    Comment {
        page: usize,
        at: Pos2,
        colour: Rgb,
        words: String,
    },
    Note {
        note: Note,
        words: Option<String>,
        colour: Option<Rgb>,
    },
    Reply {
        to: Note,
        words: String,
    },
    Remove {
        page: usize,
        ids: Vec<(u32, i32)>,
    },
    Fill {
        field: Box<Field>,
        values: Vec<String>,
    },
    /// Line `which` of the page, which reads `old`.
    Line {
        page: usize,
        which: usize,
        old: String,
        new: NewLine,
    },
    /// A picture of the page itself. `to`: None takes it away.
    Picture {
        page: usize,
        which: usize,
        old: Rect,
        to: Option<Rect>,
    },
    /// Draws on a page, or changes the drawing `id`.
    Draw {
        page: usize,
        id: Option<(u32, i32)>,
        drawing: Drawing,
    },
    Stamp {
        page: usize,
        at: Rect,
        picture: draw::Picture,
    },
    /// Turns pages to the right by so many degrees.
    Turn(Vec<usize>, i32),
    /// Cuts so much off the left, the top, the right and the bottom of pages.
    Crop(Vec<usize>, [f32; 4]),
    /// Shows all of the pages again.
    Uncrop(Vec<usize>),
    Order(Order),
}

/// A font file among the bytes that come with a question.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Font {
    length: usize,
    index: u32,
    coords: Vec<([u8; 4], f32)>,
}

/// Why a file with a password is not opened without it.
pub const LOCKED: &str = "the file is protected by a password";

/// What comes between two characters.
const BETWEEN: [&str; 3] = ["", " ", "\n"];

/// What is known of a file once it is open.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct About {
    /// Each page's size in PDF points, as shown (rotation applied).
    sizes: Vec<(f32, f32)>,
    title: Option<String>,
    version: String,
    outline: Vec<Entry>,
    /// The file asks for its table of contents to be shown.
    wants_outline: bool,
}

// ----- checking the answers ----------------------------------------------------

/// The largest side of a page that makes sense, in points.
const FAR: f32 = 1e6;

fn near(r: &Rect) -> bool {
    [r.min.x, r.min.y, r.max.x, r.max.y]
        .iter()
        .all(|v| v.is_finite() && v.abs() < 100.0 * FAR)
}

/// Whether `goal` leads to a page there is, or to an address that may be
/// opened.
fn sound(goal: &Goal, pages: usize) -> bool {
    match goal {
        Goal::Place(p) => p.page < pages && p.y.is_none_or(f32::is_finite),
        Goal::Url(u) => content::url(u, "").as_deref() == Some(u),
        _ => true,
    }
}

impl About {
    /// As the viewer can rely on it.
    pub fn checked(mut self) -> Result<About, String> {
        if self.sizes.is_empty() {
            return Err("it has no pages".into());
        }
        let ok = |v: f32| v.is_finite() && (0.0..FAR).contains(&v);
        if !self.sizes.iter().all(|(w, h)| ok(*w) && ok(*h)) {
            return Err("its pages have no size".into());
        }
        let pages = self.sizes.len();
        for e in &mut self.outline {
            e.goal = e.goal.take().filter(|g| sound(g, pages));
        }
        Ok(self)
    }
}

fn checked(mut e: Extras, page: usize, pages: usize) -> Extras {
    for l in &mut e.links {
        l.rects.retain(near);
    }
    e.links.retain(|l| sound(&l.goal, pages));
    e.notes.retain(|n| near(&n.rect));
    for n in &mut e.notes {
        n.page = page;
        n.quads.retain(near);
    }
    e.fields.retain(|f| near(&f.rect));
    for n in &mut e.notes {
        n.drawing = n.drawing.take().filter(|d| d.sound());
    }
    e
}

fn checked_things(mut t: Things) -> Things {
    let odd = |l: &Line| !near(&l.rect) || !(l.size > 0.0 && l.size < FAR);
    // (they are known by their number)
    if t.lines.iter().any(odd) || !t.pictures.iter().all(near) {
        t = Things::default();
    }
    t
}

// ----- the viewer's side -------------------------------------------------------

/// An open PDF file.
#[derive(Clone)]
pub struct Doc {
    pub data: Arc<Vec<u8>>,
    pub sizes: Vec<(f32, f32)>,
    pub bytes: usize,
    pub title: Option<String>,
    pub version: String,
    pub outline: Vec<Entry>,
    pub wants_outline: bool,
    held: Arc<Held>,
}

/// A version of the file, open at the reader until nobody has it any more.
struct Held {
    reader: Arc<PdfReader>,
    version: u32,
}

impl Drop for Held {
    fn drop(&mut self) {
        self.reader.close(self.version);
    }
}

impl Doc {
    pub fn open(bytes: Vec<u8>) -> Result<Doc, String> {
        Self::open_with(bytes, "")
    }

    /// Opens a file with its password.
    pub fn open_with(bytes: Vec<u8>, password: &str) -> Result<Doc, String> {
        let mut reader = PdfReader::new();
        reader.password = password.to_string();
        Self::open_at(Arc::new(reader), bytes)
    }

    pub fn open_at(reader: Arc<PdfReader>, bytes: Vec<u8>) -> Result<Doc, String> {
        Self::version(reader, Arc::new(bytes), None)
    }

    fn version(
        reader: Arc<PdfReader>,
        data: Arc<Vec<u8>>,
        base: Option<(u32, usize)>,
    ) -> Result<Doc, String> {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let version = NEXT.fetch_add(1, Ordering::Relaxed);
        let about = reader.open(version, &data, base)?;
        Ok(Doc {
            bytes: data.len(),
            data,
            sizes: about.sizes,
            title: about.title,
            version: about.version,
            outline: about.outline,
            wants_outline: about.wants_outline,
            held: Arc::new(Held { reader, version }),
        })
    }

    /// The file with `added` at its end.
    pub fn with(&self, added: &[u8]) -> Result<Doc, String> {
        let data = [&self.data[..], added].concat();
        let base = (self.held.version, self.data.len());
        Self::version(self.held.reader.clone(), Arc::new(data), Some(base))
    }

    fn ask(&self, ask: Ask, with: Vec<u8>, limit: Duration) -> Result<(Answer, Vec<u8>), String> {
        let Held { reader, version } = &*self.held;
        match reader.ask(*version, &self.data, ask, with, limit)? {
            (Answer::Failed(e), _) => Err(e),
            done => Ok(done),
        }
    }

    /// The text of page `index`, with where each character is.
    pub fn text(&self, index: usize) -> PageText {
        match self.ask(Ask::Text(index), Vec::new(), READING) {
            Ok((Answer::Text(all), _)) => PageText::new(super::order::in_reading_order(
                all.into_iter()
                    .filter(|(_, rect, _)| near(rect))
                    .map(|(text, rect, before)| Glyph {
                        text,
                        rect,
                        before: BETWEEN.get(usize::from(before)).copied().unwrap_or(""),
                    })
                    .collect(),
            )),
            _ => PageText::default(),
        }
    }

    /// The size in pixels of page `index` at `scale` pixels per PDF point.
    pub fn pixels(&self, index: usize, scale: f32) -> [u32; 2] {
        let (w, h) = self.sizes.get(index).copied().unwrap_or_default();
        [w, h].map(|v| ((v * scale).round() as u32).max(1))
    }

    /// Draws page `index` at `scale` pixels per PDF point, on white.
    pub fn page(&self, index: usize, scale: f32) -> Option<egui::ColorImage> {
        let (w, h) = self.sizes.get(index).copied()?;
        let scale = scale.min(MAX_SIDE as f32 / w.max(h).max(1.0)).max(0.01);
        self.draw(Wanted::whole(index, self.pixels(index, scale)))
    }

    /// Draws what is wanted of a page.
    pub fn draw(&self, want: Wanted) -> Option<egui::ColorImage> {
        if !want.sound() {
            return None;
        }
        let ask = Ask::Page(want);
        let (Answer::Page, pixels) = self.ask(ask, Vec::new(), DRAWING).ok()? else {
            return None;
        };
        let size = [want.part[2] as usize, want.part[3] as usize];
        (size[0] * size[1] * 4 == pixels.len())
            .then(|| egui::ColorImage::from_rgba_premultiplied(size, &pixels))
    }

    /// The lines and pictures of page `index` that can be changed.
    pub fn things(&self, index: usize) -> Things {
        match self.ask(Ask::Things(index), Vec::new(), READING) {
            Ok((Answer::Things(t), _)) => checked_things(t),
            _ => Things::default(),
        }
    }

    /// `pages` as a file of their own. None: all, without what earlier
    /// changes left in the file.
    pub fn extract(&self, pages: Option<Vec<usize>>) -> Result<Vec<u8>, String> {
        match self.ask(Ask::Extract(pages), Vec::new(), DRAWING)? {
            (Answer::Arranged, pdf) if pdf.starts_with(b"%PDF") => Ok(pdf),
            _ => Err("its reader gave no answer to that".into()),
        }
    }

    /// The file as it is printed, `over` (a PDF) over its pages.
    pub fn arrange(&self, plan: super::arrange::Plan, over: Vec<u8>) -> Result<Vec<u8>, String> {
        match self.ask(Ask::Arrange(plan), over, DRAWING)? {
            (Answer::Arranged, pdf) if pdf.starts_with(b"%PDF") => Ok(pdf),
            _ => Err("its reader gave no answer to that".into()),
        }
    }

    /// The links, comments and fields of page `index`.
    pub fn extras(&self, index: usize) -> Extras {
        match self.ask(Ask::Extras(index), Vec::new(), READING) {
            Ok((Answer::Extras(e), _)) => checked(e, index, self.sizes.len()),
            _ => Extras::default(),
        }
    }

    /// What has to go to the end of the file for `change`.
    pub fn change(&self, change: Change, by: &By) -> Result<String, String> {
        let mut fonts = Vec::new();
        // once more with the fonts it lacked
        for last in [false, true] {
            let mut bytes = Vec::new();
            let list = fonts.iter().map(|f| pack(f, &mut bytes)).collect();
            let ask = Ask::Change {
                change: Box::new(change.clone()),
                by: by.clone(),
                fonts: list,
            };
            let limit = match change {
                Change::Stamp { .. } | Change::Order(_) => DRAWING,
                _ => READING,
            };
            let (Answer::Changed { added, lacking }, _) = self.ask(ask, bytes, limit)? else {
                break;
            };
            if !lacking.chars.is_empty() && !last {
                fonts = look::fonts_for(&lacking);
            }
            if fonts.is_empty() || last {
                return Ok(added);
            }
        }
        Err("its reader gave no answer to that".into())
    }
}

fn pack(f: &FontFile, bytes: &mut Vec<u8>) -> Font {
    let data: &[u8] = (*f.data).as_ref();
    bytes.extend(data);
    Font {
        length: data.len(),
        index: f.index,
        coords: f.coords.clone(),
    }
}

fn unpack(fonts: Vec<Font>, mut bytes: &[u8]) -> Vec<FontFile> {
    let mut out = Vec::new();
    for f in fonts {
        let Some((data, rest)) = bytes.split_at_checked(f.length) else {
            break;
        };
        bytes = rest;
        out.push(FontFile {
            data: Arc::new(data.to_vec()),
            index: f.index,
            coords: f.coords,
            bold: false,
            italic: false,
        });
    }
    out
}

// ----- the reader's side -------------------------------------------------------

/// A file that is open where it is read.
pub struct Opened {
    pdf: Arc<Pdf>,
    places: Places,
    painters: Painters,
}

impl Opened {
    pub fn read(bytes: Vec<u8>, password: &str) -> Result<(Opened, About), String> {
        use hayro::hayro_syntax::{DecryptionError, LoadPdfError};
        let pdf = Pdf::new_with_password(bytes, password).map_err(|e| match e {
            LoadPdfError::Decryption(DecryptionError::PasswordProtected) => LOCKED.to_string(),
            LoadPdfError::Decryption(_) => "it is protected in a way that is not known".into(),
            _ => "it is not a PDF file, or it is damaged".to_string(),
        })?;
        let title = pdf
            .metadata()
            .title
            .as_deref()
            .map(content::pdf_string)
            .filter(|t| !t.trim().is_empty());
        let version = format!("{:?}", pdf.version())
            .trim_start_matches("Pdf")
            .to_string();
        let version = match version.len() {
            2 => format!("{}.{}", &version[..1], &version[1..]),
            _ => version,
        };
        let places = Places::new(&pdf);
        let about = About {
            sizes: pdf.pages().iter().map(|p| p.render_dimensions()).collect(),
            title,
            version,
            outline: content::outline(&pdf, &places),
            wants_outline: content::wants_outline(&pdf),
        };
        let opened = Opened {
            pdf: Arc::new(pdf),
            places,
            painters: Painters::default(),
        };
        Ok((opened, about))
    }

    pub fn bytes(&self) -> &[u8] {
        self.pdf.data().as_ref()
    }

    pub fn answer(&self, ask: Ask, with: Vec<u8>) -> (Answer, Vec<u8>) {
        let pdf = &self.pdf;
        let answer = match ask {
            Ask::Text(page) => {
                let glyphs = page_text(pdf, page).glyphs.into_iter();
                let between = |b| BETWEEN.iter().position(|a| *a == b).unwrap_or(0) as u8;
                Answer::Text(
                    glyphs
                        .map(|g| (g.text, g.rect, between(g.before)))
                        .collect(),
                )
            }
            Ask::Page(want) => match self.painters.draw(pdf, want) {
                Some(pixels) => return (Answer::Page, pixels),
                None => Answer::Failed("the page is damaged".into()),
            },
            Ask::Things(page) => Answer::Things(retext::read(pdf, page)),
            Ask::Extract(pages) => {
                let made = match pages {
                    Some(pages) => pages::extract(pdf, &pages),
                    None => pages::clean(pdf),
                };
                match made {
                    Ok(made) => return (Answer::Arranged, made),
                    Err(e) => Answer::Failed(e),
                }
            }
            Ask::Extras(page) => Answer::Extras(content::extras(pdf, &self.places, page)),
            Ask::Change { change, by, fonts } => {
                let fonts = unpack(fonts, &with);
                match look::with_fonts(fonts, || make(pdf, &change, &by)) {
                    (Ok(added), lacking) => Answer::Changed { added, lacking },
                    (Err(e), _) => Answer::Failed(e),
                }
            }
            Ask::Arrange(plan) => match super::arrange::arrange(pdf, &plan, with) {
                Ok(made) => return (Answer::Arranged, made),
                Err(e) => Answer::Failed(e),
            },
        };
        (answer, Vec::new())
    }
}

fn make(pdf: &Pdf, change: &Change, by: &By) -> Result<String, String> {
    match change {
        Change::Mark {
            kind,
            places,
            colour,
            words,
        } => change::mark(pdf, *kind, places, *colour, words, by),
        Change::Comment {
            page,
            at,
            colour,
            words,
        } => change::comment(pdf, *page, *at, *colour, words, by),
        Change::Note {
            note,
            words,
            colour,
        } => change::change(pdf, note, words.as_deref(), *colour, by),
        Change::Reply { to, words } => change::reply(pdf, to, words, by),
        Change::Remove { page, ids } => {
            let ids: Vec<_> = ids
                .iter()
                .map(|(n, g)| ObjectIdentifier::new(*n, *g))
                .collect();
            change::remove(pdf, *page, &ids)
        }
        Change::Fill { field, values } => change::fill(pdf, field, values),
        Change::Line {
            page,
            which,
            old,
            new,
        } => retext::change(pdf, *page, *which, old, new),
        Change::Picture {
            page,
            which,
            old,
            to,
        } => retext::picture(pdf, *page, *which, *old, *to),
        Change::Draw { page, id, drawing } => match id {
            Some((n, g)) => {
                let id = ObjectIdentifier::new(*n, *g);
                draw::change(pdf, *page, id, drawing, by)
            }
            None => draw::add(pdf, *page, drawing, by),
        },
        Change::Stamp { page, at, picture } => draw::picture(pdf, *page, *at, picture, by),
        Change::Turn(pages, by) => pages::turn(pdf, pages, *by),
        Change::Crop(pages, margins) => pages::crop(pdf, pages, *margins),
        Change::Uncrop(pages) => pages::uncrop(pdf, pages),
        Change::Order(order) => pages::order(pdf, order),
    }
}

/// Collects the characters a page draws.
struct TextDevice {
    runs: Vec<Vec<(String, Point, egui::Vec2, egui::Vec2)>>,
}

impl<'a> Device<'a> for TextDevice {
    fn draw_path(&mut self, _: &BezPath, _: DrawProps<'a>, _: &DrawMode) {}
    fn push_clip_path(&mut self, _: &ClipPath) {}
    fn push_transparency_group(
        &mut self,
        _: f32,
        _: Option<SoftMask<'a>>,
        _: BlendMode,
        _: bool,
        _: bool,
    ) {
    }
    fn draw_glyph_run(&mut self, run: &GlyphRun<'_, 'a>, props: DrawProps<'a>, _: &DrawMode) {
        let mut out = Vec::new();
        for g in run.glyphs() {
            let Some(text) = g.as_unicode().map(|u| match u {
                hayro::hayro_interpret::hayro_cmap::BfString::Char(c) => c.to_string(),
                hayro::hayro_interpret::hayro_cmap::BfString::String(s) => s,
            }) else {
                continue;
            };
            if text.chars().all(|c| c.is_control()) {
                continue;
            }
            // glyph space: 1000 units to the em
            let t = props.transform * g.transform();
            let o = t * Point::ZERO;
            let x = t * Point::new(1000.0, 0.0);
            let y = t * Point::new(0.0, 1000.0);
            out.push((
                text,
                o,
                vec2((x.x - o.x) as f32, (x.y - o.y) as f32),
                vec2((y.x - o.x) as f32, (y.y - o.y) as f32),
            ));
        }
        if !out.is_empty() {
            self.runs.push(out);
        }
    }
    fn draw_image(&mut self, _: Image<'a, '_>, _: ImageDrawProps<'a>) {}
    fn pop_clip(&mut self) {}
    fn pop_transparency_group(&mut self) {}
}

fn interpreter_settings() -> InterpreterSettings {
    InterpreterSettings::default()
}

/// The text of page `index`, with where each character is.
fn page_text(pdf: &Pdf, index: usize) -> PageText {
    let Some(page) = pdf.pages().get(index) else {
        return PageText::default();
    };
    let (w, h) = page.render_dimensions();
    let cache = InterpreterCache::new();
    let mut ctx = Context::new(
        page.initial_transform(true).to_kurbo(),
        hayro::kurbo::Rect::new(0.0, 0.0, w as f64, h as f64),
        &cache,
        page.xref(),
        interpreter_settings(),
    );
    let mut dev = TextDevice { runs: Vec::new() };
    // (hayro fails on some damaged files: the page has the text until there)
    nex_core::panics::quietly(|| interpret_page(page, &mut ctx, &mut dev));
    glyphs_of(dev.runs)
}

/// Lays out the characters drawn: their boxes, and the spaces and line
/// breaks between them.
fn glyphs_of(runs: Vec<Vec<(String, Point, egui::Vec2, egui::Vec2)>>) -> PageText {
    let mut glyphs: Vec<Glyph> = Vec::new();
    // the previous glyph: its origin, advance direction (unit), em size
    let mut prev: Option<(egui::Pos2, egui::Vec2, egui::Vec2, f32)> = None;
    for run in runs {
        for (i, (text, o, ex, ey)) in run.iter().enumerate() {
            let o = pos2(o.x as f32, o.y as f32);
            let em = ex.length().max(0.1);
            let dir = *ex / em;
            // the advance: to the next glyph of the run, if it is near
            let adv = run
                .get(i + 1)
                .map(|n| (pos2(n.1.x as f32, n.1.y as f32) - o).dot(dir))
                .filter(|a| *a > 0.0 && *a < em * 1.5)
                .unwrap_or(em * 0.5 * text.chars().count().max(1) as f32);
            // up the page: 0.8 em above the baseline, 0.2 below
            let up = *ey / ey.length().max(0.1) * em;
            let up = if ey.length() < 0.1 {
                vec2(0.0, -em)
            } else {
                up
            };
            let a = o + up * 0.8;
            let b = o - up * 0.2;
            let pts = [a, b, a + dir * adv, b + dir * adv];
            let rect = Rect::from_points(&pts);
            let before = match prev {
                None => "",
                Some((po, pdir, pend, pem)) => {
                    // distance across the line, and the gap along it
                    let across = (o - po).dot(vec2(-pdir.y, pdir.x)).abs();
                    let gap = (o - (po + pend)).dot(pdir);
                    if across > pem.min(em) * 0.5 || gap < -pem * 2.0 {
                        "\n"
                    } else if gap > pem.min(em) * 0.15
                        && !text.starts_with(' ')
                        && !glyphs.last().is_some_and(|g| g.text.ends_with(' '))
                    {
                        " "
                    } else {
                        ""
                    }
                }
            };
            prev = Some((o, dir, dir * adv, em));
            glyphs.push(Glyph {
                text: text.clone(),
                rect,
                before,
            });
        }
    }
    PageText::new(glyphs)
}

#[cfg(test)]
pub fn by_for_tests() -> By {
    By {
        author: "Test".into(),
        date: change::pdf_date(0),
    }
}

// ----- how some types are written ----------------------------------------------

/// The number of an object.
pub mod id {
    use super::*;
    use serde::{Deserializer, Serializer};

    pub fn serialize<S: Serializer>(id: &ObjectIdentifier, s: S) -> Result<S::Ok, S::Error> {
        (id.obj_number, id.gen_number).serialize(s)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<ObjectIdentifier, D::Error> {
        let (n, g) = Deserialize::deserialize(d)?;
        Ok(ObjectIdentifier::new(n, g))
    }
}

pub mod maybe_id {
    use super::*;
    use serde::{Deserializer, Serializer};

    pub fn serialize<S: Serializer>(
        id: &Option<ObjectIdentifier>,
        s: S,
    ) -> Result<S::Ok, S::Error> {
        id.map(|id| (id.obj_number, id.gen_number)).serialize(s)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(
        d: D,
    ) -> Result<Option<ObjectIdentifier>, D::Error> {
        let id: Option<(u32, i32)> = Deserialize::deserialize(d)?;
        Ok(id.map(|(n, g)| ObjectIdentifier::new(n, g)))
    }
}
