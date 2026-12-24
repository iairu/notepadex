//! Beyond Notepad++: PDF files open in a PDF viewer, as images open in
//! the image viewer (crate::image_view). A `.pdf` file shows its pages in
//! its tab instead of its bytes: one under another, to scroll through,
//! drawn by hayro (a PDF renderer in pure Rust, so the desktop build and
//! the web app need no native library). The header has the page number
//! (type one to go there), the zoom (Automatic, Fit Width, Fit Page, or
//! −/+ and Ctrl+wheel, Ctrl+Plus/Minus/0) and a search field (Ctrl+F,
//! Enter / Shift+Enter for the next / previous match). Drag over the text
//! to select it, Ctrl+C copies it, Ctrl+A selects all of it. "Open as
//! Text" shows the file's bytes in the editor, as Notepad++ does;
//! View > PDF Viewer turns the viewer off altogether.
//!
//! For reviewing: a panel with the table of contents and the comments
//! ([`side`]); links, marks, comments and form fields over the pages
//! ([`review`]). A change goes to the end of the file as the format has it
//! ([`write`]) and is an edit of the document like any other: it is saved
//! with Ctrl+S, and Ctrl+Z undoes it.

mod change;
mod content;
mod look;
mod review;
mod side;
#[cfg(test)]
pub mod tests;
mod write;

use crate::app::App;
use crate::scroll_menu::ResponseExt as _;
use content::{pdf_string, Entry, Extras, Goal, Note, Places};
use egui::{pos2, vec2, Color32, Rect, Sense, Stroke, Ui};
use hayro::hayro_interpret::font::GlyphRun;
use hayro::hayro_interpret::{
    interpret_page, BlendMode, ClipPath, Context, Device, DrawMode, DrawProps, Image,
    ImageDrawProps, InterpreterCache, InterpreterSettings, SoftMask, TransformExt,
};
use hayro::hayro_syntax::object::ObjectIdentifier;
use hayro::hayro_syntax::Pdf;
use hayro::kurbo::{BezPath, Point};
use look::Markup;
use review::{Card, Edit, Subject, Tool, Typing};
use side::{Picked, Side};
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::Arc;

pub const CMD_PDF_VIEWER: i32 = 900_850;
pub const CMD_PDF_AS_TEXT: i32 = 900_851;
pub const CMD_PDF_ZOOM_IN: i32 = 900_852;
pub const CMD_PDF_ZOOM_OUT: i32 = 900_853;
pub const CMD_PDF_ZOOM_AUTO: i32 = 900_854;
pub const CMD_PDF_FIT_WIDTH: i32 = 900_855;
pub const CMD_PDF_FIT_PAGE: i32 = 900_856;
pub const CMD_PDF_ACTUAL: i32 = 900_857;
pub const CMD_PDF_NEXT_PAGE: i32 = 900_858;
pub const CMD_PDF_PREV_PAGE: i32 = 900_859;
pub const CMD_PDF_FIRST_PAGE: i32 = 900_860;
pub const CMD_PDF_LAST_PAGE: i32 = 900_861;
pub const CMD_PDF_FIND: i32 = 900_862;
pub const CMD_PDF_GOTO_PAGE: i32 = 900_863;
pub const CMD_PDF_COPY: i32 = 900_864;
pub const CMD_PDF_SELECT_ALL: i32 = 900_865;
// the numbers after 900_869 are taken
pub const CMD_PDF_CONTENTS: i32 = 933_100;
pub const CMD_PDF_COMMENTS: i32 = 933_101;
pub const CMD_PDF_HIGHLIGHT: i32 = 933_102;
pub const CMD_PDF_UNDERLINE: i32 = 933_103;
pub const CMD_PDF_STRIKEOUT: i32 = 933_104;
pub const CMD_PDF_COMMENT: i32 = 933_105;
pub const CMD_PDF_NEXT_COMMENT: i32 = 933_106;
pub const CMD_PDF_PREV_COMMENT: i32 = 933_107;
pub const CMD_PDF_BACK: i32 = 933_108;

pub fn handles(id: i32) -> bool {
    (CMD_PDF_VIEWER..=CMD_PDF_SELECT_ALL).contains(&id)
        || (CMD_PDF_CONTENTS..=CMD_PDF_BACK).contains(&id)
}

pub fn palette_entries() -> impl Iterator<Item = (String, i32)> {
    [
        ("View: PDF Viewer", CMD_PDF_VIEWER),
        ("PDF: Show as Text / as PDF", CMD_PDF_AS_TEXT),
        ("PDF: Zoom In", CMD_PDF_ZOOM_IN),
        ("PDF: Zoom Out", CMD_PDF_ZOOM_OUT),
        ("PDF: Automatic Zoom", CMD_PDF_ZOOM_AUTO),
        ("PDF: Fit Width", CMD_PDF_FIT_WIDTH),
        ("PDF: Fit Page", CMD_PDF_FIT_PAGE),
        ("PDF: Actual Size", CMD_PDF_ACTUAL),
        ("PDF: Next Page", CMD_PDF_NEXT_PAGE),
        ("PDF: Previous Page", CMD_PDF_PREV_PAGE),
        ("PDF: First Page", CMD_PDF_FIRST_PAGE),
        ("PDF: Last Page", CMD_PDF_LAST_PAGE),
        ("PDF: Find", CMD_PDF_FIND),
        ("PDF: Go to Page", CMD_PDF_GOTO_PAGE),
        ("PDF: Copy Selected Text", CMD_PDF_COPY),
        ("PDF: Select All Text", CMD_PDF_SELECT_ALL),
        ("PDF: Table of Contents", CMD_PDF_CONTENTS),
        ("PDF: List of Comments", CMD_PDF_COMMENTS),
        ("PDF: Highlight", CMD_PDF_HIGHLIGHT),
        ("PDF: Underline", CMD_PDF_UNDERLINE),
        ("PDF: Strikethrough", CMD_PDF_STRIKEOUT),
        ("PDF: Add Comment", CMD_PDF_COMMENT),
        ("PDF: Next Comment", CMD_PDF_NEXT_COMMENT),
        ("PDF: Previous Comment", CMD_PDF_PREV_COMMENT),
        ("PDF: Back to Before the Link", CMD_PDF_BACK),
    ]
    .into_iter()
    .map(|(t, id)| (t.to_string(), id))
}

/// Whether the viewer opens `path` (by its name).
pub fn is_pdf(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("pdf"))
}

/// Screen points per PDF point at 100%: a page shows at its printed size
/// on a 96 dpi screen, as in PDF readers.
const POINTS: f32 = 96.0 / 72.0;
/// Space around and between the pages (screen points).
const GAP: f32 = 12.0;
/// The largest side of a page's picture, in pixels.
const MAX_SIDE: usize = 8192;

/// The zoom steps: 10% to 800%.
const STEPS: &[f32] = &[
    0.1, 0.25, 0.33, 0.5, 0.67, 0.75, 0.8, 0.9, 1.0, 1.1, 1.25, 1.5, 1.75, 2.0, 2.5, 3.0, 4.0, 5.0,
    6.0, 8.0,
];

/// The next zoom step up or down from `z`.
pub fn zoom_step(z: f32, up: bool) -> f32 {
    if up {
        STEPS.iter().copied().find(|s| *s > z + 1e-3).unwrap_or(8.0)
    } else {
        STEPS
            .iter()
            .rev()
            .copied()
            .find(|s| *s < z - 1e-3)
            .unwrap_or(0.1)
    }
}

/// How the pages are sized.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Zoom {
    /// As pdf.js: the page's width, but not above 125%; a landscape page
    /// fits whole.
    Auto,
    Width,
    Page,
    Scale(f32),
}

/// The zoom (1.0 = 100%) that `zoom` comes to for pages of `widest` ×
/// `tallest` PDF points in a tab of `area` screen points.
pub fn resolve_zoom(zoom: Zoom, widest: f32, tallest: f32, area: egui::Vec2) -> f32 {
    let w = ((area.x - 2.0 * GAP) / (widest.max(1.0) * POINTS)).max(0.05);
    let h = ((area.y - 2.0 * GAP) / (tallest.max(1.0) * POINTS)).max(0.05);
    let z = match zoom {
        Zoom::Scale(s) => s,
        Zoom::Width => w,
        Zoom::Page => w.min(h),
        Zoom::Auto if widest > tallest => w.min(h),
        Zoom::Auto => w.min(1.25),
    };
    z.clamp(0.05, 8.0)
}

/// One character of a page's text, where it is on the page.
#[derive(Clone, Debug)]
pub struct Glyph {
    pub text: String,
    /// In PDF points from the page's top left corner (as shown).
    pub rect: Rect,
    /// What comes between the previous character and this one: nothing,
    /// a space or a line break.
    pub before: &'static str,
}

/// A page's text.
#[derive(Default, Debug)]
pub struct PageText {
    pub glyphs: Vec<Glyph>,
    /// The text in lower case, and the glyph each of its bytes came from
    /// (for the search).
    lower: String,
    owner: Vec<usize>,
}

impl PageText {
    fn new(glyphs: Vec<Glyph>) -> Self {
        let mut lower = String::new();
        let mut owner = Vec::new();
        for (i, g) in glyphs.iter().enumerate() {
            if i > 0 {
                lower.push_str(g.before);
                owner.extend(std::iter::repeat_n(i, g.before.len()));
            }
            let l = g.text.to_lowercase();
            owner.extend(std::iter::repeat_n(i, l.len()));
            lower.push_str(&l);
        }
        PageText {
            glyphs,
            lower,
            owner,
        }
    }

    /// The glyph ranges (start, end exclusive) where `needle` (in lower
    /// case) is.
    fn find(&self, needle: &str) -> Vec<(usize, usize)> {
        if needle.is_empty() {
            return Vec::new();
        }
        self.lower
            .match_indices(needle)
            .map(|(at, m)| (self.owner[at], self.owner[at + m.len() - 1] + 1))
            .collect()
    }

    /// The text of glyphs `start..end`.
    pub fn text(&self, start: usize, end: usize) -> String {
        let mut s = String::new();
        for (i, g) in self.glyphs[start..end.min(self.glyphs.len())]
            .iter()
            .enumerate()
        {
            if i > 0 {
                s.push_str(g.before);
            }
            s.push_str(&g.text);
        }
        s
    }

    /// The lines of glyphs `start..end`: a rectangle around each.
    fn lines(&self, start: usize, end: usize) -> Vec<Rect> {
        let mut out: Vec<Rect> = Vec::new();
        let glyphs = self.glyphs.get(start..end.min(self.glyphs.len()));
        let mut new = true;
        for g in glyphs.unwrap_or_default() {
            new |= g.before == "\n";
            if g.text.trim().is_empty() {
                continue;
            }
            match out.last_mut().filter(|_| !new) {
                Some(line) => *line = line.union(g.rect),
                None => out.push(g.rect),
            }
            new = false;
        }
        out
    }

    /// The glyph nearest to `p` (PDF points), and whether `p` is past its
    /// middle (the selection then takes it in).
    fn hit(&self, p: egui::Pos2) -> Option<(usize, bool)> {
        let mut best: Option<(usize, f32)> = None;
        for (i, g) in self.glyphs.iter().enumerate() {
            let r = g.rect;
            // the line counts much more than the column
            let dy = if p.y < r.top() {
                r.top() - p.y
            } else if p.y > r.bottom() {
                p.y - r.bottom()
            } else {
                0.0
            };
            let dx = if p.x < r.left() {
                r.left() - p.x
            } else if p.x > r.right() {
                p.x - r.right()
            } else {
                0.0
            };
            let d = dy * 4.0 + dx;
            if best.is_none_or(|(_, b)| d < b) {
                best = Some((i, d));
            }
        }
        best.map(|(i, _)| (i, p.x > self.glyphs[i].rect.center().x))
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
pub fn page_text(pdf: &Pdf, index: usize) -> PageText {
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

/// Draws page `index` at `scale` pixels per PDF point, on white.
pub fn render_page(pdf: &Pdf, index: usize, scale: f32) -> Option<egui::ColorImage> {
    let page = pdf.pages().get(index)?;
    let (w, h) = page.render_dimensions();
    let longest = w.max(h).max(1.0);
    let scale = scale.min(MAX_SIDE as f32 / longest).max(0.01);
    // (hayro fails on some damaged files)
    let pix = nex_core::panics::quietly(|| {
        hayro::render(
            page,
            &hayro::RenderCache::new(),
            &interpreter_settings(),
            &hayro::RenderSettings::default(),
            &hayro::PixmapSettings {
                x_scale: scale,
                y_scale: scale,
                bg_color: hayro::vello_cpu::color::palette::css::WHITE,
            },
        )
    })?;
    let size = [pix.width() as usize, pix.height() as usize];
    if size[0] == 0 || size[1] == 0 {
        return None;
    }
    Some(egui::ColorImage::from_rgba_premultiplied(
        size,
        pix.data_as_u8_slice(),
    ))
}

/// A page's picture.
struct Rendered {
    texture: egui::TextureHandle,
    /// Pixels per PDF point.
    scale: f32,
}

/// An open PDF file.
struct Doc {
    pdf: Arc<Pdf>,
    /// Each page's size in PDF points, as shown (rotation applied).
    sizes: Vec<(f32, f32)>,
    bytes: usize,
    title: Option<String>,
    version: String,
    places: Places,
    outline: Vec<Entry>,
    /// The file asks for its table of contents to be shown.
    wants_outline: bool,
}

/// A page drawn: its number, scale and picture.
#[cfg(not(target_arch = "wasm32"))]
type Drawn = (usize, f32, Option<egui::ColorImage>);

/// Where in the text: page and glyph.
type Spot = (usize, usize);

/// Where to scroll.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Target {
    /// To the top of a page.
    Page(usize),
    /// To so many PDF points down a page: with that near the top of the
    /// window, or with some of what is above it.
    Place(usize, f32),
    Match(usize, f32),
}

/// The viewer of one tab.
struct View {
    revision: u64,
    doc: Result<Doc, String>,
    zoom: Zoom,
    /// What it came to last frame.
    resolved: f32,
    pages: HashMap<usize, Rendered>,
    /// Pages being drawn (desktop: on other threads), with their scale.
    pending: HashMap<usize, f32>,
    #[cfg(not(target_arch = "wasm32"))]
    done: (
        std::sync::mpsc::Sender<Drawn>,
        std::sync::mpsc::Receiver<Drawn>,
    ),
    /// The text of the pages read so far.
    text: Vec<Option<PageText>>,
    /// The selection: where the drag started and where it is.
    selection: Option<(Spot, Spot)>,
    /// The page shown (from 0).
    current: usize,
    /// Scroll there next frame.
    scroll_to: Option<Target>,
    /// The scroll offset last frame.
    scroll: egui::Vec2,
    /// The page number field.
    page_field: String,
    page_field_focus: bool,
    search: String,
    search_focus: bool,
    /// The matches of `search`: page, glyphs.
    matches: Vec<(usize, usize, usize)>,
    match_index: usize,
    /// The search the matches are of, and how many pages they cover.
    searched: (String, usize),
    /// Searched again after a change: the pages stay where they are.
    quiet: bool,
    /// The links, comments and fields of the pages read so far.
    extras: HashMap<usize, Extras>,
    /// How many pages, from the first, were read for the list of comments.
    scanned: usize,
    /// The entries of the table of contents that show those below them.
    open_entries: HashSet<usize>,
    /// Where links were followed from: the page, and points down it.
    back: Vec<(usize, f32)>,
    tool: Tool,
    card: Option<Card>,
    typing: Option<Typing>,
    /// The field that gets the keyboard next.
    next_field: Option<ObjectIdentifier>,
    /// The document's text gives the file's bytes back.
    exact: bool,
}

/// The viewer's state: on or off, the tabs shown as text, and each tab's
/// document.
pub struct Pdfs {
    /// View > PDF Viewer.
    pub enabled: bool,
    pub as_text: HashSet<u64>,
    views: HashMap<u64, View>,
    /// Whether the panel with the contents and the comments is open. None:
    /// where the file asks for it.
    pub sidebar: Option<bool>,
    side: Side,
    side_width: f32,
    /// The colour to mark with (crate::pdf_view::review::COLOURS).
    colour: usize,
}

impl Default for Pdfs {
    fn default() -> Self {
        Pdfs {
            enabled: true,
            as_text: HashSet::new(),
            views: HashMap::new(),
            sidebar: None,
            side: Side::Contents,
            side_width: 230.0,
            colour: 0,
        }
    }
}

/// Whether tab `index` shows its PDF rather than its text.
pub fn shows(app: &App, index: usize) -> bool {
    let tab = &app.tabs[index];
    app.pdfs.enabled
        && !app.pdfs.as_text.contains(&tab.id)
        && tab.doc.path.as_deref().is_some_and(is_pdf)
}

/// Whether the active tab shows a PDF.
pub fn active(app: &App) -> bool {
    !app.tabs.is_empty()
        && shows(
            app,
            crate::views::document_index(app, app.active.min(app.tabs.len() - 1)),
        )
}

fn bytes_of(app: &App, index: usize) -> Vec<u8> {
    let doc = &app.tabs[index].doc;
    #[cfg(not(target_arch = "wasm32"))]
    if let Some(p) = doc.path.as_ref().filter(|_| !doc.is_dirty()) {
        if let Ok(b) = std::fs::read(p) {
            return b;
        }
    }
    doc.to_bytes()
}

/// Reads a PDF file.
fn open(bytes: Vec<u8>) -> Result<Doc, String> {
    let len = bytes.len();
    let pdf = Pdf::new(bytes).map_err(|e| match e {
        hayro::hayro_syntax::LoadPdfError::Decryption(_) => {
            "the file is protected by a password".to_string()
        }
        _ => "it is not a PDF file, or it is damaged".to_string(),
    })?;
    let sizes: Vec<(f32, f32)> = pdf.pages().iter().map(|p| p.render_dimensions()).collect();
    if sizes.is_empty() {
        return Err("it has no pages".into());
    }
    let title = pdf
        .metadata()
        .title
        .as_deref()
        .map(pdf_string)
        .filter(|t| !t.trim().is_empty());
    let version = format!("{:?}", pdf.version())
        .trim_start_matches("Pdf")
        .to_string();
    let version = match version.len() {
        2 => format!("{}.{}", &version[..1], &version[1..]),
        _ => version,
    };
    let places = Places::new(&pdf);
    Ok(Doc {
        outline: content::outline(&pdf, &places),
        wants_outline: content::wants_outline(&pdf),
        places,
        pdf: Arc::new(pdf),
        sizes,
        bytes: len,
        title,
        version,
    })
}

fn ensure(app: &mut App, index: usize) {
    let tab = &app.tabs[index];
    let (id, rev) = (tab.id, tab.doc.revision());
    if app.pdfs.views.get(&id).is_some_and(|v| v.revision == rev) {
        return;
    }
    let doc = open(bytes_of(app, index));
    let mut old = app.pdfs.views.remove(&id);
    if let (Some(v), Ok(new)) = (&mut old, &doc) {
        if v.page_count() == new.sizes.len() {
            // changed, undone or written anew: all else stays as it was
            let mut v = old.unwrap();
            v.renew(doc.unwrap_or_else(|_| unreachable!()), None);
            v.revision = rev;
            app.pdfs.views.insert(id, v);
            return;
        }
    }
    let pages = doc.as_ref().map(|d| d.sizes.len()).unwrap_or(0);
    let current = old
        .as_ref()
        .map(|v| v.current.min(pages.saturating_sub(1)))
        .unwrap_or(0);
    let open_entries = doc
        .iter()
        .flat_map(|d| d.outline.iter().enumerate())
        .filter(|(_, e)| e.open)
        .map(|(i, _)| i)
        .collect();
    app.pdfs.views.insert(
        id,
        View {
            revision: rev,
            doc,
            zoom: old.as_ref().map(|v| v.zoom).unwrap_or(Zoom::Auto),
            resolved: 1.0,
            pages: HashMap::new(),
            pending: HashMap::new(),
            #[cfg(not(target_arch = "wasm32"))]
            done: std::sync::mpsc::channel(),
            text: (0..pages).map(|_| None).collect(),
            selection: None,
            current,
            scroll_to: old.is_some().then_some(Target::Page(current)),
            scroll: egui::Vec2::ZERO,
            page_field: (current + 1).to_string(),
            page_field_focus: false,
            search: old.as_ref().map(|v| v.search.clone()).unwrap_or_default(),
            search_focus: false,
            matches: Vec::new(),
            match_index: 0,
            searched: (String::new(), 0),
            quiet: false,
            extras: HashMap::new(),
            scanned: 0,
            open_entries,
            back: Vec::new(),
            tool: Tool::Select,
            card: None,
            typing: None,
            next_field: None,
            exact: false,
        },
    );
}

/// The top of each page and the content's size, in screen points, at
/// `zoom`.
fn layout(sizes: &[(f32, f32)], zoom: f32) -> (Vec<f32>, egui::Vec2) {
    let mut tops = Vec::with_capacity(sizes.len());
    let mut y = GAP;
    let mut widest: f32 = 0.0;
    for (w, h) in sizes {
        tops.push(y);
        y += h * POINTS * zoom + GAP;
        widest = widest.max(w * POINTS * zoom);
    }
    (tops, vec2(widest + 2.0 * GAP, y))
}

impl View {
    fn page_count(&self) -> usize {
        self.doc.as_ref().map(|d| d.sizes.len()).unwrap_or(0)
    }

    fn go_to_page(&mut self, page: usize) {
        let n = self.page_count();
        if n == 0 {
            return;
        }
        self.current = page.min(n - 1);
        self.page_field = (self.current + 1).to_string();
        // resolved to points once the zoom is known
        self.scroll_to = Some(Target::Page(self.current));
    }

    /// Takes in the document as it is after a change. `page`: only that one
    /// looks different. None: any may.
    fn renew(&mut self, doc: Doc, page: Option<usize>) {
        self.doc = Ok(doc);
        // the old pictures show until the new ones are there, and those
        // being drawn come too late
        self.pending.clear();
        #[cfg(not(target_arch = "wasm32"))]
        {
            self.done = std::sync::mpsc::channel();
        }
        match page {
            Some(p) => self.changed(p),
            None => {
                self.pages.values_mut().for_each(|r| r.scale = 0.0);
                self.extras.clear();
                self.scanned = 0;
                self.text.fill_with(|| None);
                self.selection = None;
                self.matches.clear();
                self.searched.1 = 0;
                self.quiet = true;
            }
        }
    }

    /// Page `i` looks different now.
    fn changed(&mut self, i: usize) {
        if let Some(r) = self.pages.get_mut(&i) {
            r.scale = 0.0;
        }
        self.extras.remove(&i);
        self.read_extras(i);
    }

    /// Reads the links, comments and fields of page `i` if not read yet.
    fn read_extras(&mut self, i: usize) {
        let Ok(doc) = &self.doc else {
            return;
        };
        self.extras
            .entry(i)
            .or_insert_with(|| content::extras(&doc.pdf, &doc.places, i));
    }

    /// Goes on reading the pages for the list of comments, for a moment;
    /// true while pages are left.
    fn scan_step(&mut self) -> bool {
        let began = web_time::Instant::now();
        while self.scanned < self.page_count() {
            if began.elapsed().as_millis() >= 4 {
                return true;
            }
            self.read_extras(self.scanned);
            self.scanned += 1;
        }
        false
    }

    fn all_notes(&self) -> impl Iterator<Item = &Note> {
        self.extras.values().flat_map(|e| &e.notes)
    }

    fn note(&self, page: usize, id: ObjectIdentifier) -> Option<&Note> {
        let notes = &self.extras.get(&page)?.notes;
        notes.iter().find(|n| n.id == Some(id))
    }

    /// The answers to a comment, and the answers to those.
    fn replies<'a>(&'a self, n: &Note) -> impl Iterator<Item = &'a Note> {
        let all = self.extras.get(&n.page).map(|e| &e.notes[..]);
        let all = all.unwrap_or_default();
        let mut to: Vec<ObjectIdentifier> = n.id.into_iter().collect();
        let mut found = Vec::new();
        let mut i = 0;
        while let Some(id) = to.get(i).copied() {
            for r in all.iter().filter(|r| r.reply_to == Some(id)) {
                if r.id.is_none_or(|r| !to.contains(&r)) {
                    found.push(r);
                    to.extend(r.id);
                }
            }
            i += 1;
        }
        found.sort_by(|a, b| a.date.cmp(&b.date));
        found.into_iter()
    }

    /// The text a mark is on.
    fn marked_text(&mut self, n: &Note) -> String {
        if n.quads.is_empty() {
            return String::new();
        }
        self.read_text(n.page);
        let Some(Some(t)) = self.text.get(n.page) else {
            return String::new();
        };
        let mut out = String::new();
        for g in &t.glyphs {
            if n.quads.iter().any(|q| q.contains(g.rect.center())) {
                if !out.is_empty() && !g.before.is_empty() {
                    out.push(' ');
                }
                out.push_str(&g.text);
            }
        }
        out.trim().to_string()
    }

    /// Opens the window of a comment.
    fn open_note(&mut self, page: usize, id: ObjectIdentifier) {
        self.read_extras(page);
        let Some(n) = self.note(page, id) else {
            return;
        };
        self.card = Some(Card {
            subject: Subject::Note(id),
            page,
            at: n.rect,
            text: n.text.clone(),
            reply: String::new(),
            focus: true,
        });
    }

    /// Goes to a comment and opens it.
    fn show_note(&mut self, page: usize, id: ObjectIdentifier) {
        self.open_note(page, id);
        if let Some(c) = &self.card {
            self.scroll_to = Some(Target::Match(page, c.at.top()));
        }
    }

    /// The next comment after the one that is open, or after the top of the
    /// window.
    fn next_note(&mut self, forward: bool) {
        while self.scan_step() {}
        let mut all: Vec<(usize, f32, ObjectIdentifier)> = self
            .all_notes()
            .filter(|n| n.reply_to.is_none())
            .filter_map(|n| Some((n.page, n.rect.top(), n.id?)))
            .collect();
        all.sort_by(|a, b| (a.0, a.1).partial_cmp(&(b.0, b.1)).unwrap());
        let open = self.card.as_ref().and_then(|c| c.note());
        let at = open.and_then(|id| all.iter().position(|n| n.2 == id));
        let next = match (at, forward) {
            (Some(i), true) => all.get(i + 1).or(all.first()),
            (Some(i), false) => i.checked_sub(1).map(|i| &all[i]).or(all.last()),
            (None, true) => all.iter().find(|n| n.0 >= self.current).or(all.first()),
            (None, false) => all.iter().rfind(|n| n.0 < self.current).or(all.last()),
        };
        if let Some(&(page, _, id)) = next {
            self.show_note(page, id);
        }
    }

    /// The page and the point of it at the top of the window.
    fn here(&self) -> (usize, f32) {
        let Ok(doc) = &self.doc else {
            return (0, 0.0);
        };
        let (tops, _) = layout(&doc.sizes, self.resolved);
        let y = self.scroll.y + GAP;
        let page = tops.iter().rposition(|t| *t <= y + 1.0).unwrap_or(0);
        (page, ((y - tops[page]) / (POINTS * self.resolved)).max(0.0))
    }

    /// Follows a link or an entry of the contents within the document.
    fn go(&mut self, goal: &Goal) {
        let last = self.page_count().saturating_sub(1);
        let (page, y) = match goal {
            Goal::Place(p) => (p.page, p.y),
            Goal::NextPage => ((self.current + 1).min(last), None),
            Goal::PreviousPage => (self.current.saturating_sub(1), None),
            Goal::FirstPage => (0, None),
            Goal::LastPage => (last, None),
            Goal::Url(_) => return,
        };
        let here = self.here();
        self.back.push(here);
        self.go_to_page(page);
        if let Some(y) = y {
            self.scroll_to = Some(Target::Place(page, y));
        }
    }

    /// The selected text as pieces to mark: a rectangle for each line.
    fn selected_places(&self) -> review::Places {
        let Some((a, b)) = self.selection else {
            return Vec::new();
        };
        let (s, e) = if a <= b { (a, b) } else { (b, a) };
        let mut out = Vec::new();
        for p in s.0..=e.0 {
            let Some(Some(t)) = self.text.get(p) else {
                continue;
            };
            let from = if p == s.0 { s.1 } else { 0 };
            let to = if p == e.0 { e.1 } else { t.glyphs.len() };
            let lines = t.lines(from, to);
            if !lines.is_empty() {
                out.push((p, lines));
            }
        }
        out
    }

    fn set_zoom(&mut self, zoom: Zoom) {
        self.zoom = zoom;
        // keep the same page in view
        self.scroll_to = Some(Target::Page(self.current));
    }

    /// Reads the text of page `i` if not read yet.
    fn read_text(&mut self, i: usize) {
        let Ok(doc) = &self.doc else {
            return;
        };
        if i < self.text.len() && self.text[i].is_none() {
            self.text[i] = Some(page_text(&doc.pdf, i));
        }
    }

    /// The selected text.
    fn selected_text(&self) -> String {
        let Some((a, b)) = self.selection else {
            return String::new();
        };
        let (s, e) = if a <= b { (a, b) } else { (b, a) };
        let mut out = String::new();
        for p in s.0..=e.0 {
            let Some(Some(t)) = self.text.get(p) else {
                continue;
            };
            let from = if p == s.0 { s.1 } else { 0 };
            let to = if p == e.0 { e.1 } else { t.glyphs.len() };
            if from >= to {
                continue;
            }
            if !out.is_empty() {
                out.push('\n');
            }
            out.push_str(&t.text(from, to));
        }
        out
    }

    fn select_all(&mut self) {
        let n = self.page_count();
        for i in 0..n {
            self.read_text(i);
        }
        let last = self
            .text
            .last()
            .and_then(|t| t.as_ref())
            .map(|t| t.glyphs.len())
            .unwrap_or(0);
        self.selection = (n > 0).then_some(((0, 0), (n - 1, last)));
    }

    /// Searches the pages read so far, reading a few more each frame;
    /// true while pages are left.
    fn search_step(&mut self) -> bool {
        let needle = self.search.to_lowercase();
        let n = self.page_count();
        if needle != self.searched.0 {
            self.searched = (needle.clone(), 0);
            self.matches.clear();
            self.match_index = 0;
            self.quiet = false;
        }
        if needle.is_empty() || self.searched.1 >= n {
            return false;
        }
        let budget = if crate::platform::IS_WEB { 3 } else { 12 };
        let start = self.searched.1;
        let first_new = self.matches.is_empty();
        for p in start..(start + budget).min(n) {
            self.read_text(p);
            if let Some(Some(t)) = self.text.get(p) {
                for (s, e) in t.find(&needle) {
                    self.matches.push((p, s, e));
                }
            }
            self.searched.1 = p + 1;
        }
        // the first match found: show it
        if first_new && !self.matches.is_empty() && !self.quiet {
            self.match_index = self
                .matches
                .iter()
                .position(|m| m.0 >= self.current)
                .unwrap_or(0);
            self.reveal_match();
        }
        let more = self.searched.1 < n;
        self.quiet &= more;
        more
    }

    fn next_match(&mut self, forward: bool) {
        if self.matches.is_empty() {
            return;
        }
        let n = self.matches.len();
        self.match_index = if forward {
            (self.match_index + 1) % n
        } else {
            (self.match_index + n - 1) % n
        };
        self.reveal_match();
    }

    /// Scrolls to the current match, a little above it.
    fn reveal_match(&mut self) {
        let Some(&(p, s, e)) = self.matches.get(self.match_index) else {
            return;
        };
        self.selection = Some(((p, s), (p, e)));
        self.current = p;
        self.page_field = (p + 1).to_string();
        let y = self.text[p]
            .as_ref()
            .and_then(|t| t.glyphs.get(s))
            .map(|g| g.rect.top())
            .unwrap_or(0.0);
        self.scroll_to = Some(Target::Match(p, y));
    }
}

pub fn run(app: &mut App, ctx: &egui::Context, id: i32) {
    if app.tabs.is_empty() {
        return;
    }
    let index = app.active.min(app.tabs.len() - 1);
    let tab_id = app.tabs[crate::views::document_index(app, index)].id;
    match id {
        CMD_PDF_VIEWER => {
            app.pdfs.enabled = !app.pdfs.enabled;
            return;
        }
        CMD_PDF_AS_TEXT => {
            let own = app.tabs[index].id;
            if !app.pdfs.as_text.remove(&own) {
                app.pdfs.as_text.insert(own);
            }
            if !app.tabs[index].doc.path.as_deref().is_some_and(is_pdf) {
                app.notify(ctx, "The document is not a PDF file");
            }
            return;
        }
        _ => {}
    }
    let shown = crate::views::document_index(app, index);
    let colour = app.pdfs.colour;
    let Some(v) = app.pdfs.views.get_mut(&tab_id) else {
        return;
    };
    let n = v.page_count();
    let marks = match id {
        CMD_PDF_HIGHLIGHT => Some(Markup::Highlight),
        CMD_PDF_UNDERLINE => Some(Markup::Underline),
        CMD_PDF_STRIKEOUT => Some(Markup::Strikeout),
        _ => None,
    };
    match id {
        _ if n == 0 => {}
        CMD_PDF_CONTENTS | CMD_PDF_COMMENTS => {
            let side = match id {
                CMD_PDF_CONTENTS => Side::Contents,
                _ => Side::Comments,
            };
            let open = Pdfs::side_open(app.pdfs.sidebar, v);
            app.pdfs.sidebar = Some(!open || app.pdfs.side != side);
            app.pdfs.side = side;
        }
        CMD_PDF_HIGHLIGHT | CMD_PDF_UNDERLINE | CMD_PDF_STRIKEOUT => {
            let kind = marks.unwrap_or(Markup::Highlight);
            let places = v.selected_places();
            if !places.is_empty() {
                v.selection = None;
                let edit = Edit::Mark(kind, places, colour, String::new());
                review::apply(app, ctx, shown, edit);
            } else if v.tool == Tool::Mark(kind) {
                v.tool = Tool::Select;
            } else {
                v.tool = Tool::Mark(kind);
                app.notify(ctx, "Drag over text to mark it. Esc stops.");
            }
        }
        CMD_PDF_COMMENT => {
            let places = v.selected_places();
            if let Some((page, rects)) = places.first() {
                v.card = Some(Card {
                    page: *page,
                    at: rects[0],
                    subject: Subject::Text(places),
                    text: String::new(),
                    reply: String::new(),
                    focus: true,
                });
            } else if v.tool == Tool::Comment {
                v.tool = Tool::Select;
            } else {
                v.tool = Tool::Comment;
                app.notify(ctx, "Click where the comment goes. Esc stops.");
            }
        }
        CMD_PDF_NEXT_COMMENT => v.next_note(true),
        CMD_PDF_PREV_COMMENT => v.next_note(false),
        CMD_PDF_BACK => {
            if let Some((page, y)) = v.back.pop() {
                v.current = page;
                v.scroll_to = Some(Target::Place(page, y));
            }
        }
        CMD_PDF_ZOOM_IN => v.set_zoom(Zoom::Scale(zoom_step(v.resolved, true))),
        CMD_PDF_ZOOM_OUT => v.set_zoom(Zoom::Scale(zoom_step(v.resolved, false))),
        CMD_PDF_ZOOM_AUTO => v.set_zoom(Zoom::Auto),
        CMD_PDF_FIT_WIDTH => v.set_zoom(Zoom::Width),
        CMD_PDF_FIT_PAGE => v.set_zoom(Zoom::Page),
        CMD_PDF_ACTUAL => v.set_zoom(Zoom::Scale(1.0)),
        CMD_PDF_NEXT_PAGE => v.go_to_page((v.current + 1).min(n.saturating_sub(1))),
        CMD_PDF_PREV_PAGE => v.go_to_page(v.current.saturating_sub(1)),
        CMD_PDF_FIRST_PAGE => v.go_to_page(0),
        CMD_PDF_LAST_PAGE => v.go_to_page(n.saturating_sub(1)),
        CMD_PDF_FIND => v.search_focus = true,
        CMD_PDF_GOTO_PAGE => v.page_field_focus = true,
        CMD_PDF_COPY => {
            let t = v.selected_text();
            if !t.is_empty() {
                ctx.copy_text(t);
            }
        }
        CMD_PDF_SELECT_ALL => v.select_all(),
        _ => {}
    }
}

/// Gets the document of tab `index` ready for a change of its PDF, or says
/// why there can be none.
fn ready(app: &mut App, index: usize) -> Result<(), String> {
    ensure(app, index);
    let tab = &mut app.tabs[index];
    if tab.view.read_only {
        return Err("the document is read-only".into());
    }
    if tab.doc.is_outside() {
        return Err("the file is too large".into());
    }
    let v = app.pdfs.views.get_mut(&tab.id).ok_or("it is not open")?;
    let pdf = &v.doc.as_ref().map_err(|e| e.clone())?.pdf;
    if v.exact {
        return Ok(());
    }
    // the document holds the file as text: not in every encoding are that
    // the same bytes again
    let bytes = pdf.data().as_ref();
    if tab.doc.to_bytes() != bytes {
        if tab.doc.is_dirty() {
            return Err("its text cannot hold it".into());
        }
        let mut doc =
            nex_core::Document::from_bytes_as(bytes, Some(nex_core::Encoding::CodePage(1252)));
        if doc.to_bytes() != bytes {
            return Err("its text cannot hold it".into());
        }
        doc.path = tab.doc.path.clone();
        tab.doc = doc;
        v.revision = tab.doc.revision();
    }
    v.exact = true;
    Ok(())
}

/// Puts `added` at the end of the PDF of tab `index`, as one undo step.
/// `page` is the page that was changed, `filled` that a form field was.
fn append(
    app: &mut App,
    index: usize,
    added: &str,
    page: usize,
    filled: bool,
) -> Result<(), String> {
    let tab = &mut app.tabs[index];
    let v = app.pdfs.views.get_mut(&tab.id).ok_or("it is not open")?;
    let old = v.doc.as_ref().map_err(|e| e.clone())?;
    let mut bytes = old.pdf.data().as_ref().to_vec();
    bytes.extend(added.as_bytes());
    let new = open(bytes)?;
    if new.sizes != old.sizes {
        return Err("the file is damaged".into());
    }
    let doc = &mut tab.doc;
    let end = doc.len_chars();
    doc.begin_undo_group();
    doc.replace_range(end, end, added);
    doc.end_undo_group();
    v.revision = doc.revision();
    // (a field may be on more than one page, and its text is new)
    v.renew(new, (!filled).then_some(page));
    v.read_extras(page);
    Ok(())
}

/// A command changed the text behind the pages of tab `id`: that would
/// damage the PDF, so it is taken back. `before` is from [`guard`].
pub fn keep(app: &mut App, ctx: &egui::Context, before: Guard) {
    let Some(tab) = app.tabs.iter_mut().find(|t| t.id == before.tab) else {
        return;
    };
    if tab.doc.revision() == before.revision && tab.doc.encoding == before.encoding {
        return;
    }
    tab.doc.encoding = before.encoding;
    if tab.doc.revision() != before.revision {
        let text = before.text.into_text();
        for _ in 0..100 {
            if !tab.doc.undo() || tab.doc.text() == text {
                break;
            }
        }
    }
    app.notify(ctx, "To edit the bytes of the PDF, choose Open as Text");
}

/// Puts what is being typed in a form field into the document: a command
/// may save it.
pub fn typed(app: &mut App, ctx: &egui::Context) {
    if !active(app) {
        return;
    }
    let index = crate::views::document_index(app, app.active.min(app.tabs.len() - 1));
    let Some(v) = app.pdfs.views.get_mut(&app.tabs[index].id) else {
        return;
    };
    let Some(t) = v.typing.take() else {
        return;
    };
    let field = v.extras.iter().find_map(|(page, e)| {
        let f = e.fields.iter().find(|f| f.widget == t.widget)?;
        (f.value() != t.text).then_some(*page)
    });
    if let Some(page) = field {
        review::apply(app, ctx, index, Edit::Fill(page, t.widget, vec![t.text]));
    }
}

/// The document of the active tab as it was before a command.
pub struct Guard {
    tab: u64,
    revision: u64,
    encoding: nex_core::Encoding,
    text: nex_core::FrozenText,
}

/// What [`keep`] needs, when the active tab shows a PDF and `id` is not a
/// command that may change it.
pub fn guard(app: &App, id: i32) -> Option<Guard> {
    use crate::resources::cmd::*;
    if !active(app) || matches!(id, IDM_EDIT_UNDO | IDM_EDIT_REDO | IDM_FILE_RELOAD) {
        return None;
    }
    let tab = &app.tabs[app.active.min(app.tabs.len() - 1)];
    Some(Guard {
        tab: tab.id,
        revision: tab.doc.revision(),
        encoding: tab.doc.encoding,
        text: tab.doc.frozen_text(),
    })
}

/// View > PDF Viewer's panel, for the settings: "yes", "no" or "auto".
pub fn sidebar_setting(app: &App) -> &'static str {
    match app.pdfs.sidebar {
        Some(true) => "yes",
        Some(false) => "no",
        None => "auto",
    }
}

/// The Notepad++ command `id` as the PDF viewer has it, when the active
/// tab shows a PDF: Find, Copy, Select All, Go To, Zoom.
pub fn translate(app: &App, id: i32) -> Option<i32> {
    use crate::resources::cmd::*;
    if !active(app) {
        return None;
    }
    Some(match id {
        IDM_SEARCH_FIND | IDM_SEARCH_REPLACE => CMD_PDF_FIND,
        IDM_SEARCH_GOTOLINE => CMD_PDF_GOTO_PAGE,
        IDM_EDIT_COPY => CMD_PDF_COPY,
        IDM_EDIT_SELECTALL => CMD_PDF_SELECT_ALL,
        IDM_VIEW_ZOOMIN => CMD_PDF_ZOOM_IN,
        IDM_VIEW_ZOOMOUT => CMD_PDF_ZOOM_OUT,
        IDM_VIEW_ZOOMRESTORE => CMD_PDF_ZOOM_AUTO,
        _ => return None,
    })
}

pub fn checked(app: &App, id: i32) -> bool {
    match id {
        CMD_PDF_VIEWER => app.pdfs.enabled,
        CMD_PDF_AS_TEXT => app
            .tabs
            .get(app.active)
            .is_some_and(|t| app.pdfs.as_text.contains(&t.id)),
        CMD_PDF_CONTENTS | CMD_PDF_COMMENTS => {
            let side = match id {
                CMD_PDF_CONTENTS => Side::Contents,
                _ => Side::Comments,
            };
            active(app)
                && app.pdfs.side == side
                && app
                    .tabs
                    .get(app.active)
                    .and_then(|t| app.pdfs.views.get(&t.id))
                    .is_some_and(|v| Pdfs::side_open(app.pdfs.sidebar, v))
        }
        _ => false,
    }
}

/// Forgets the documents of closed tabs.
pub fn frame(app: &mut App) {
    if app.pdfs.views.is_empty() && app.pdfs.as_text.is_empty() {
        return;
    }
    let ids: HashSet<u64> = app.tabs.iter().map(|t| t.id).collect();
    app.pdfs.views.retain(|id, _| ids.contains(id));
    app.pdfs.as_text.retain(|id| ids.contains(id));
}

/// Asks for page `i` drawn at `scale`.
fn request(v: &mut View, ctx: &egui::Context, tab_id: u64, i: usize, scale: f32) {
    let Ok(doc) = &v.doc else {
        return;
    };
    #[cfg(not(target_arch = "wasm32"))]
    {
        // a few at a time, each on its own thread
        if v.pending.len() >= 3 {
            return;
        }
        v.pending.insert(i, scale);
        let pdf = doc.pdf.clone();
        let tx = v.done.0.clone();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let img = render_page(&pdf, i, scale);
            let _ = tx.send((i, scale, img));
            ctx.request_repaint();
        });
        let _ = tab_id;
    }
    #[cfg(target_arch = "wasm32")]
    {
        // one page a frame
        if !v.pending.is_empty() {
            return;
        }
        v.pending.insert(i, scale);
        if let Some(img) = render_page(&doc.pdf, i, scale) {
            let texture = ctx.load_texture(
                format!("pdf-{tab_id}-{i}"),
                img,
                egui::TextureOptions::LINEAR,
            );
            v.pages.insert(i, Rendered { texture, scale });
        }
        ctx.request_repaint();
    }
}

/// Takes in the pages drawn since last frame.
fn receive(v: &mut View, ctx: &egui::Context, tab_id: u64) {
    #[cfg(not(target_arch = "wasm32"))]
    while let Ok((i, scale, img)) = v.done.1.try_recv() {
        v.pending.remove(&i);
        if let Some(img) = img {
            let texture = ctx.load_texture(
                format!("pdf-{tab_id}-{i}"),
                img,
                egui::TextureOptions::LINEAR,
            );
            v.pages.insert(i, Rendered { texture, scale });
        }
    }
    #[cfg(target_arch = "wasm32")]
    {
        let _ = (ctx, tab_id);
        v.pending.clear();
    }
}

/// The buttons for marks and comments. True when a colour was picked while
/// text is selected.
fn review_tools(ui: &mut Ui, v: &mut View, colour: &mut usize, command: &mut Option<i32>) -> bool {
    let mut picked = false;
    let marking = matches!(v.tool, Tool::Mark(_));
    if ui
        .selectable_label(marking, "Highlight")
        .on_hover_text("Highlight the selected text, or the text you drag over next")
        .clicked()
    {
        *command = Some(match v.tool {
            Tool::Mark(Markup::Underline) => CMD_PDF_UNDERLINE,
            Tool::Mark(Markup::Strikeout) => CMD_PDF_STRIKEOUT,
            _ => CMD_PDF_HIGHLIGHT,
        });
    }
    let (name, c) = review::COLOURS[*colour];
    let menu = review::swatch(ui, &format!("Colour: {name}"), c, false);
    egui::Popup::menu(&menu).show(|ui| {
        ui.horizontal(|ui| {
            for (i, (name, c)) in review::COLOURS.iter().enumerate() {
                if review::swatch(ui, name, *c, i == *colour).clicked() {
                    *colour = i;
                    picked = v.selection.is_some_and(|(a, b)| a != b);
                    ui.close();
                }
            }
        });
        ui.separator();
        for (label, id) in [
            ("Underline", CMD_PDF_UNDERLINE),
            ("Strikethrough", CMD_PDF_STRIKEOUT),
        ] {
            if ui.button(label).clicked() {
                *command = Some(id);
                ui.close();
            }
        }
    });
    if ui
        .selectable_label(v.tool == Tool::Comment, "Comment")
        .on_hover_text("Comment on the selected text, or on the place you click next")
        .clicked()
    {
        *command = Some(CMD_PDF_COMMENT);
    }
    picked
}

/// Draws tab `index`'s PDF in place of its editor.
pub fn show(app: &mut App, ui: &mut Ui, index: usize) {
    ensure(app, index);
    let tab_id = app.tabs[index].id;
    let t = app.theme;
    let bg = if matches!(t.mode, crate::theme::Mode::Dark(_)) {
        Color32::from_gray(0x38)
    } else {
        Color32::from_gray(0xD8)
    };
    let full = ui.available_rect_before_wrap();
    ui.allocate_rect(full, Sense::hover());
    let painter = ui.painter_at(full);
    painter.rect_filled(full, 0.0, bg);
    let header = Rect::from_min_size(full.min, vec2(full.width(), 30.0));
    painter.rect_filled(header, 0.0, t.bg);
    painter.line_segment(
        [header.left_bottom(), header.right_bottom()],
        Stroke::new(1.0, t.line),
    );
    let mut area = Rect::from_min_max(pos2(full.left(), header.bottom() + 1.0), full.max);
    let mut command = None;
    let focused = index == app.active && !app.palette.open;
    let ctx = ui.ctx().clone();
    let selection_color = t.selection.gamma_multiply(0.45);
    let match_color = Color32::from_rgba_unmultiplied(255, 200, 0, 90);
    let Some(v) = app.pdfs.views.get_mut(&tab_id) else {
        return;
    };
    receive(v, &ctx, tab_id);
    let mut did = review::Did::default();
    let sidebar = Pdfs::side_open(app.pdfs.sidebar, v);
    let mut side_at = None;
    if sidebar && area.width() > 2.0 * side::MIN {
        let (left, rest) = side::place(ui, &mut app.pdfs.side_width, area, tab_id);
        side_at = Some(left);
        area = rest;
    }

    let (widest, tallest) = match &v.doc {
        Ok(d) => d
            .sizes
            .iter()
            .fold((0f32, 0f32), |(a, b), (w, h)| (a.max(*w), b.max(*h))),
        Err(_) => (1.0, 1.0),
    };
    let zoom = resolve_zoom(v.zoom, widest, tallest, area.size());
    let old_zoom = v.resolved;
    v.resolved = zoom;
    let n = v.page_count();

    // the search goes on through the pages, and the list of comments
    if v.search_step() || (sidebar && v.scan_step()) {
        ctx.request_repaint();
    }
    // the panel (a click takes effect in this frame)
    if let Some(rect) = side_at {
        match side::show(ui, v, &mut app.pdfs.side, rect, &t, tab_id) {
            Some(Picked::Goal(g)) => did.goal = Some(g),
            Some(Picked::Note(page, id)) => v.show_note(page, id),
            None => {}
        }
    }

    // the header
    {
        let mut hui = ui.new_child(egui::UiBuilder::new().max_rect(header.shrink2(vec2(8.0, 3.0))));
        let about = v.doc.as_ref().ok().map(|d| {
            (
                format!(
                    "PDF {}  ·  {}",
                    d.version,
                    crate::image_view::file_size(d.bytes)
                ),
                d.title.clone(),
            )
        });
        hui.horizontal_centered(|ui| {
            match about {
                Some((info, title)) => {
                    if ui
                        .selectable_label(sidebar, "Contents")
                        .on_hover_text("Table of contents and list of comments")
                        .clicked()
                    {
                        app.pdfs.sidebar = Some(!sidebar);
                    }
                    ui.separator();
                    if !v.back.is_empty()
                        && ui
                            .small_button("⏴")
                            .on_hover_text("Back to before the link")
                            .clicked()
                    {
                        command = Some(CMD_PDF_BACK);
                    }
                    if ui
                        .small_button("⏶")
                        .on_hover_text("Previous Page")
                        .clicked()
                    {
                        command = Some(CMD_PDF_PREV_PAGE);
                    }
                    let field = ui.add(
                        egui::TextEdit::singleline(&mut v.page_field)
                            .id_salt(("pdf_page", tab_id))
                            .desired_width(36.0)
                            .align(egui::Align2::CENTER_CENTER),
                    );
                    if v.page_field_focus {
                        field.request_focus();
                        v.page_field_focus = false;
                    }
                    if field.lost_focus() {
                        match v.page_field.trim().parse::<usize>() {
                            Ok(p) if p >= 1 => v.go_to_page(p - 1),
                            _ => v.page_field = (v.current + 1).to_string(),
                        }
                    } else if !field.has_focus() {
                        let s = (v.current + 1).to_string();
                        if v.page_field != s {
                            v.page_field = s;
                        }
                    }
                    ui.label(format!("/ {n}"));
                    if ui.small_button("⏷").on_hover_text("Next Page").clicked() {
                        command = Some(CMD_PDF_NEXT_PAGE);
                    }
                    ui.separator();
                    if review_tools(ui, v, &mut app.pdfs.colour, &mut command) {
                        // the colour of the text already selected
                        command = Some(CMD_PDF_HIGHLIGHT);
                    }
                    // where there is room for it
                    if full.width() > 1080.0 {
                        ui.separator();
                        let l = ui.weak(info);
                        if let Some(title) = title {
                            l.on_hover_text(title);
                        }
                    }
                }
                None => {
                    ui.weak("The PDF file could not be read");
                }
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui
                    .button("Open as Text")
                    .on_hover_text("Show the file's bytes in the editor, as Notepad++ does")
                    .clicked()
                {
                    command = Some(CMD_PDF_AS_TEXT);
                }
                if v.doc.is_err() {
                    return;
                }
                ui.separator();
                // the search
                let found = if v.search.is_empty() {
                    String::new()
                } else if v.matches.is_empty() {
                    if v.searched.1 < n {
                        "…".into()
                    } else {
                        "No matches".into()
                    }
                } else {
                    format!(
                        "{} of {}{}",
                        v.match_index + 1,
                        v.matches.len(),
                        if v.searched.1 < n { "+" } else { "" }
                    )
                };
                if ui
                    .small_button("⏷")
                    .on_hover_text("Next Match (Enter)")
                    .clicked()
                {
                    v.next_match(true);
                }
                if ui
                    .small_button("⏶")
                    .on_hover_text("Previous Match (Shift+Enter)")
                    .clicked()
                {
                    v.next_match(false);
                }
                if !found.is_empty() {
                    let c = if v.matches.is_empty() && v.searched.1 >= n {
                        t.error
                    } else {
                        t.dim_text
                    };
                    ui.colored_label(c, found);
                }
                let search = ui.add(
                    egui::TextEdit::singleline(&mut v.search)
                        .id_salt(("pdf_search", tab_id))
                        .hint_text("Find in PDF")
                        .desired_width(150.0),
                );
                if v.search_focus {
                    search.request_focus();
                    v.search_focus = false;
                }
                if search.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                    let back = ui.input(|i| i.modifiers.shift);
                    v.next_match(!back);
                    search.request_focus();
                }
                if search.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                    v.search.clear();
                    v.selection = None;
                }
                ui.separator();
                // the zoom
                let zl = |z: Zoom| match z {
                    Zoom::Auto => "Automatic".to_string(),
                    Zoom::Width => "Fit Width".to_string(),
                    Zoom::Page => "Fit Page".to_string(),
                    Zoom::Scale(s) => format!("{:.0}%", s * 100.0),
                };
                if ui
                    .small_button("+")
                    .on_hover_text("Zoom In (Ctrl+Plus)")
                    .clicked()
                {
                    command = Some(CMD_PDF_ZOOM_IN);
                }
                egui::ComboBox::from_id_salt(("pdf_zoom", tab_id))
                    .selected_text(match v.zoom {
                        Zoom::Scale(_) => format!("{:.0}%", zoom * 100.0),
                        z => format!("{} ({:.0}%)", zl(z), zoom * 100.0),
                    })
                    .width(130.0)
                    .show_ui(ui, |ui| {
                        for (z, id) in [
                            (Zoom::Auto, CMD_PDF_ZOOM_AUTO),
                            (Zoom::Width, CMD_PDF_FIT_WIDTH),
                            (Zoom::Page, CMD_PDF_FIT_PAGE),
                        ] {
                            if ui.selectable_label(v.zoom == z, zl(z)).clicked() {
                                command = Some(id);
                            }
                        }
                        ui.separator();
                        for s in [0.5, 0.75, 1.0, 1.25, 1.5, 2.0, 3.0, 4.0] {
                            if ui
                                .selectable_label(v.zoom == Zoom::Scale(s), zl(Zoom::Scale(s)))
                                .clicked()
                            {
                                v.set_zoom(Zoom::Scale(s));
                            }
                        }
                    });
                if ui
                    .small_button("−")
                    .on_hover_text("Zoom Out (Ctrl+Minus)")
                    .clicked()
                {
                    command = Some(CMD_PDF_ZOOM_OUT);
                }
            });
        });
    }

    let doc_sizes = match &v.doc {
        Err(e) => {
            painter.text(
                area.center(),
                egui::Align2::CENTER_CENTER,
                format!("This PDF file could not be shown: {e}"),
                egui::FontId::proportional(14.0),
                t.dim_text,
            );
            return;
        }
        Ok(d) => d.sizes.clone(),
    };
    let (tops, content) = layout(&doc_sizes, zoom);

    // where to scroll: where it was asked, or kept in place when the zoom
    // changed
    let mut offset = None;
    if let Some(to) = v.scroll_to.take() {
        let place = |p: usize, y: f32, above: f32| {
            let top = tops.get(p).copied().unwrap_or(0.0);
            vec2(v.scroll.x, (top + y * POINTS * zoom - above).max(0.0))
        };
        offset = Some(match to {
            Target::Page(p) => place(p, 0.0, GAP),
            Target::Place(p, y) => place(p, y, GAP),
            Target::Match(p, y) => place(p, y, area.height() / 3.0),
        });
    } else if (old_zoom - zoom).abs() > 1e-4 && old_zoom > 0.0 {
        let r = zoom / old_zoom;
        let mid = v.scroll.y + area.height() / 2.0;
        offset = Some(vec2(
            v.scroll.x * r,
            (mid * r - area.height() / 2.0).max(0.0),
        ));
    }

    let mut sui = ui.new_child(egui::UiBuilder::new().max_rect(area));
    let mut scroll_area = egui::ScrollArea::both()
        .id_salt(("pdf_view", tab_id))
        .auto_shrink([false, false]);
    if let Some(o) = offset {
        scroll_area = scroll_area.scroll_offset(o);
    }
    let pixels_per_point = ctx.pixels_per_point();
    let wanted_scale = zoom * POINTS * pixels_per_point;
    let max_side = ctx.input(|i| i.max_texture_side).min(MAX_SIDE);
    let mut drag_to: Option<Spot> = None;
    let mut drag_from: Option<Spot> = None;
    let mut clicked_off = false;
    let mut word_at: Option<Spot> = None;
    let mut page_id = None;
    let mut pages_at: HashMap<usize, Rect> = HashMap::new();
    let mut released = false;
    let mut placed = None;
    let out = scroll_area.show_viewport(&mut sui, |ui, viewport| {
        let origin = ui.min_rect().min;
        let width = content.x.max(area.width());
        let (rect, resp) = ui.allocate_exact_size(vec2(width, content.y), Sense::click_and_drag());
        let _ = rect;
        let painter = ui.painter();
        let mut visible = Vec::new();
        let mut best = (0usize, f32::MIN);
        for (i, (w, h)) in doc_sizes.iter().enumerate() {
            let size = vec2(w * POINTS * zoom, h * POINTS * zoom);
            let top = tops[i];
            if top > viewport.bottom() + 400.0 || top + size.y < viewport.top() - 400.0 {
                continue;
            }
            let page_rect = Rect::from_min_size(origin + vec2((width - size.x) / 2.0, top), size);
            // the page shown: the most of it in view
            let seen = (top + size.y).min(viewport.bottom()) - top.max(viewport.top());
            if seen > best.1 {
                best = (i, seen);
            }
            visible.push((i, page_rect));
            painter.rect_filled(
                page_rect.translate(vec2(1.5, 2.0)),
                0.0,
                Color32::from_black_alpha(60),
            );
            painter.rect_filled(page_rect, 0.0, Color32::WHITE);
            match v.pages.get(&i) {
                Some(r) => {
                    painter.image(
                        r.texture.id(),
                        page_rect,
                        Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
                        Color32::WHITE,
                    );
                }
                None => {
                    painter.text(
                        page_rect.center(),
                        egui::Align2::CENTER_CENTER,
                        format!("Page {}", i + 1),
                        egui::FontId::proportional(14.0),
                        Color32::GRAY,
                    );
                }
            }
            // the matches and the selection
            let to_screen = |r: Rect| {
                Rect::from_min_max(
                    page_rect.min + r.min.to_vec2() * POINTS * zoom,
                    page_rect.min + r.max.to_vec2() * POINTS * zoom,
                )
            };
            if let Some(Some(text)) = v.text.get(i) {
                if !v.search.is_empty() {
                    for (mi, (p, s, e)) in v.matches.iter().enumerate() {
                        if *p != i || mi == v.match_index {
                            continue;
                        }
                        for g in text.glyphs.get(*s..*e).unwrap_or_default() {
                            painter.rect_filled(to_screen(g.rect), 0.0, match_color);
                        }
                    }
                }
                if let Some((a, b)) = v.selection {
                    let (s, e) = if a <= b { (a, b) } else { (b, a) };
                    if (s.0..=e.0).contains(&i) {
                        let from = if i == s.0 { s.1 } else { 0 };
                        let to = if i == e.0 { e.1 } else { text.glyphs.len() };
                        for g in text
                            .glyphs
                            .get(from..to.min(text.glyphs.len()))
                            .unwrap_or(&[])
                        {
                            painter.rect_filled(to_screen(g.rect), 0.0, selection_color);
                        }
                    }
                }
            }
        }
        if best.1 > f32::MIN {
            v.current = best.0;
        }
        // draw the pages in view at the zoom, nearest first
        visible.sort_by_key(|(i, _)| (*i as i64 - v.current as i64).abs());
        for (i, page_rect) in &visible {
            let i = *i;
            let (w, h) = doc_sizes[i];
            let scale = wanted_scale.min(max_side as f32 / w.max(h).max(1.0));
            let fresh = v
                .pages
                .get(&i)
                .is_some_and(|r| (r.scale - scale).abs() / scale < 0.02);
            if !fresh
                && !v.pending.contains_key(&i)
                && page_rect.intersects(viewport.translate(origin.to_vec2()))
            {
                request(v, &ctx, tab_id, i, scale);
            }
        }
        // forget the pictures of pages far away
        let near: HashSet<usize> = visible.iter().map(|(i, _)| *i).collect();
        v.pages
            .retain(|i, _| near.contains(i) || i.abs_diff(v.current) <= 2);

        // links, comments and fields lie over the page: a click is theirs,
        // dragging selects the text below
        for (i, page_rect) in &visible {
            if page_rect.intersects(ui.clip_rect()) {
                review::overlay(ui, v, *i, *page_rect, zoom, &mut did);
            }
        }
        pages_at = visible.iter().map(|(i, r)| (*i, *r)).collect();

        // the text under the pointer
        let spot_at = |v: &mut View, pos: egui::Pos2| -> Option<Spot> {
            let (i, r) = visible
                .iter()
                .min_by(|a, b| {
                    let da = a.1.distance_sq_to_pos(pos);
                    let db = b.1.distance_sq_to_pos(pos);
                    da.total_cmp(&db)
                })
                .copied()?;
            v.read_text(i);
            let text = v.text.get(i)?.as_ref()?;
            let p = pos2(
                (pos.x - r.left()) / (POINTS * zoom),
                (pos.y - r.top()) / (POINTS * zoom),
            );
            let (g, after) = text.hit(p)?;
            Some((i, g + after as usize))
        };
        let pointer = resp.interact_pointer_pos();
        page_id = Some(resp.id);
        // the pages take the keyboard from the search field when clicked
        if resp.drag_started() || resp.clicked() {
            resp.request_focus();
        }
        if resp.drag_started() {
            if let Some(p) = ui.input(|i| i.pointer.press_origin()) {
                drag_from = spot_at(v, p);
            }
        }
        if resp.dragged() {
            if let Some(p) = pointer {
                drag_to = spot_at(v, p);
                // scroll when dragged past the edges
                let vp = viewport.translate(origin.to_vec2());
                if p.y > vp.bottom() - 10.0 || p.y < vp.top() + 10.0 {
                    ui.scroll_with_delta(vec2(
                        0.0,
                        if p.y > vp.bottom() - 10.0 {
                            -12.0
                        } else {
                            12.0
                        },
                    ));
                }
            }
        }
        released = resp.drag_stopped();
        if resp.clicked() {
            clicked_off = true;
            if let (Tool::Comment, Some(p)) = (v.tool, pointer) {
                placed = visible.iter().find(|(_, r)| r.contains(p)).map(|(i, r)| {
                    let at = (p - r.min) / (POINTS * zoom);
                    (*i, at.to_pos2())
                });
            }
        }
        if resp.double_clicked() {
            if let Some(p) = pointer {
                word_at = spot_at(v, p);
            }
        }
        if resp.hovered() {
            ctx.set_cursor_icon(match v.tool {
                Tool::Comment => egui::CursorIcon::Crosshair,
                _ => egui::CursorIcon::Text,
            });
        }
        resp.scroll_context_menu(|ui| {
            let has = v.selection.is_some_and(|(a, b)| a != b);
            if ui.add_enabled(has, egui::Button::new("Copy")).clicked() {
                command = Some(CMD_PDF_COPY);
                ui.close();
            }
            if ui.button("Select All").clicked() {
                command = Some(CMD_PDF_SELECT_ALL);
                ui.close();
            }
            ui.separator();
            for (label, id) in [
                ("Highlight", CMD_PDF_HIGHLIGHT),
                ("Underline", CMD_PDF_UNDERLINE),
                ("Strikethrough", CMD_PDF_STRIKEOUT),
                ("Add Comment…", CMD_PDF_COMMENT),
            ] {
                if ui.add_enabled(has, egui::Button::new(label)).clicked() {
                    command = Some(id);
                    ui.close();
                }
            }
            ui.separator();
            if ui.button("Find…").clicked() {
                command = Some(CMD_PDF_FIND);
                ui.close();
            }
            if ui.button("Go to Page…").clicked() {
                command = Some(CMD_PDF_GOTO_PAGE);
                ui.close();
            }
            ui.separator();
            if ui.button("Open as Text").clicked() {
                command = Some(CMD_PDF_AS_TEXT);
                ui.close();
            }
        });
    });
    v.scroll = out.state.clamped_offset();

    if let Some(a) = drag_from {
        v.selection = Some((a, a));
    }
    if let (Some(b), Some((a, _))) = (drag_to, v.selection) {
        v.selection = Some((a, b));
    }
    if clicked_off && drag_from.is_none() {
        v.selection = None;
    }
    if let Some((p, g)) = word_at {
        // the word around the glyph
        if let Some(Some(text)) = v.text.get(p) {
            let is_word = |i: usize| {
                text.glyphs
                    .get(i)
                    .is_some_and(|g| g.text.chars().all(|c| c.is_alphanumeric() || c == '_'))
            };
            let at = g.saturating_sub(1).min(text.glyphs.len().saturating_sub(1));
            let at = if is_word(at) {
                at
            } else {
                g.min(text.glyphs.len().saturating_sub(1))
            };
            let mut s = at;
            while s > 0 && is_word(s - 1) && text.glyphs[s].before.is_empty() {
                s -= 1;
            }
            let mut e = at + 1;
            while e < text.glyphs.len() && is_word(e) && text.glyphs[e].before.is_empty() {
                e += 1;
            }
            v.selection = Some(((p, s), (p, e)));
        }
    }

    // the marker: what was dragged over is marked at once
    if released && command.is_none() {
        if let Tool::Mark(kind) = v.tool {
            let places = v.selected_places();
            if !places.is_empty() {
                v.selection = None;
                did.edits
                    .push(Edit::Mark(kind, places, app.pdfs.colour, String::new()));
            }
        }
    }
    if let Some((page, at)) = placed {
        v.tool = Tool::Select;
        v.card = Some(Card {
            subject: Subject::Spot(at),
            page,
            at: Rect::from_center_size(at, egui::Vec2::splat(look::SIGN as f32)),
            text: String::new(),
            reply: String::new(),
            focus: true,
        });
    }
    // the comment that is open, once its page is where it will be
    if focused && offset.is_none() {
        let page = v.card.as_ref().and_then(|c| pages_at.get(&c.page));
        let page = page.map(|r| (*r, zoom));
        review::card(&ctx, v, &mut app.pdfs.colour, area, page, &mut did);
    } else if v.card.is_some() {
        ctx.request_repaint();
    }

    let keys_free = ctx.memory(|m| m.focused().is_none_or(|f| Some(f) == page_id));
    if focused && command.is_none() && !ctx.text_edit_focused() {
        use crate::resources::cmd::{IDM_EDIT_REDO, IDM_EDIT_UNDO};
        use egui::{Key, Modifiers};
        ui.input_mut(|i| {
            if i.consume_key(Modifiers::COMMAND | Modifiers::SHIFT, Key::Z)
                || i.consume_key(Modifiers::COMMAND, Key::Y)
            {
                command = Some(IDM_EDIT_REDO);
            } else if i.consume_key(Modifiers::COMMAND, Key::Z) {
                command = Some(IDM_EDIT_UNDO);
            }
        });
    }
    if focused && command.is_none() && keys_free {
        ui.input_mut(|i| {
            use egui::{Key, Modifiers};
            let copy = i.events.iter().any(|e| matches!(e, egui::Event::Copy));
            if copy {
                i.events.retain(|e| !matches!(e, egui::Event::Copy));
                command = Some(CMD_PDF_COPY);
            } else if i.consume_key(Modifiers::COMMAND, Key::Plus)
                || i.consume_key(Modifiers::COMMAND, Key::Equals)
            {
                command = Some(CMD_PDF_ZOOM_IN);
            } else if i.consume_key(Modifiers::COMMAND, Key::Minus) {
                command = Some(CMD_PDF_ZOOM_OUT);
            } else if i.consume_key(Modifiers::COMMAND, Key::Num0) {
                command = Some(CMD_PDF_ZOOM_AUTO);
            } else if i.consume_key(Modifiers::COMMAND, Key::Num1) {
                command = Some(CMD_PDF_ACTUAL);
            } else if i.consume_key(Modifiers::COMMAND, Key::F) {
                command = Some(CMD_PDF_FIND);
            } else if i.consume_key(Modifiers::COMMAND, Key::A) {
                command = Some(CMD_PDF_SELECT_ALL);
            } else if i.consume_key(Modifiers::COMMAND, Key::G) {
                command = Some(CMD_PDF_GOTO_PAGE);
            } else if i.consume_key(Modifiers::NONE, Key::PageDown)
                || i.consume_key(Modifiers::NONE, Key::ArrowRight)
            {
                command = Some(CMD_PDF_NEXT_PAGE);
            } else if i.consume_key(Modifiers::NONE, Key::PageUp)
                || i.consume_key(Modifiers::NONE, Key::ArrowLeft)
            {
                command = Some(CMD_PDF_PREV_PAGE);
            } else if i.consume_key(Modifiers::COMMAND, Key::Home)
                || i.consume_key(Modifiers::NONE, Key::Home)
            {
                command = Some(CMD_PDF_FIRST_PAGE);
            } else if i.consume_key(Modifiers::COMMAND, Key::End)
                || i.consume_key(Modifiers::NONE, Key::End)
            {
                command = Some(CMD_PDF_LAST_PAGE);
            } else if i.consume_key(Modifiers::NONE, Key::F3) {
                v.next_match(true);
            } else if i.consume_key(Modifiers::SHIFT, Key::F3) {
                v.next_match(false);
            } else if v.tool != Tool::Select && i.consume_key(Modifiers::NONE, Key::Escape) {
                v.tool = Tool::Select;
            } else if !v.back.is_empty() && i.consume_key(Modifiers::ALT, Key::ArrowLeft) {
                command = Some(CMD_PDF_BACK);
            }
        });
    }
    // Ctrl+wheel and pinch zoom
    if focused && ui.rect_contains_pointer(area) {
        let pinch = ctx.input(|i| i.zoom_delta());
        if (pinch - 1.0).abs() > 1e-4 {
            v.zoom = Zoom::Scale((zoom * pinch).clamp(0.1, 8.0));
            ctx.request_repaint();
        }
    }
    let mut url = None;
    match did.goal {
        Some(Goal::Url(u)) => url = Some(u),
        Some(g) => {
            v.go(&g);
            ctx.request_repaint();
        }
        None => {}
    }
    if let Some(text) = did.copy {
        ctx.copy_text(text);
    }
    if let Some(u) = url {
        if let Err(e) = crate::platform::open_url(&ctx, &u) {
            app.notify(&ctx, format!("{u}: {e}"));
        }
    }
    for edit in did.edits {
        review::apply(app, &ctx, index, edit);
        ctx.request_repaint();
    }
    if let Some(id) = command {
        if index != app.active {
            app.activate(index);
        }
        app.pending_commands.push(id);
    }
}
