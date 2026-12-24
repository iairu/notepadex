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

use crate::app::App;
use crate::scroll_menu::ResponseExt as _;
use egui::{pos2, vec2, Color32, Rect, Sense, Stroke, Ui};
use hayro::hayro_interpret::font::GlyphRun;
use hayro::hayro_interpret::{
    interpret_page, BlendMode, ClipPath, Context, Device, DrawMode, DrawProps, Image,
    ImageDrawProps, InterpreterCache, InterpreterSettings, SoftMask, TransformExt,
};
use hayro::hayro_syntax::Pdf;
use hayro::kurbo::{BezPath, Point};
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

pub fn handles(id: i32) -> bool {
    (CMD_PDF_VIEWER..=CMD_PDF_SELECT_ALL).contains(&id)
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
    interpret_page(page, &mut ctx, &mut dev);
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
    let pix = hayro::render(
        page,
        &hayro::RenderCache::new(),
        &interpreter_settings(),
        &hayro::RenderSettings::default(),
        &hayro::PixmapSettings {
            x_scale: scale,
            y_scale: scale,
            bg_color: hayro::vello_cpu::color::palette::css::WHITE,
        },
    );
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
}

/// A page drawn: its number, scale and picture.
#[cfg(not(target_arch = "wasm32"))]
type Drawn = (usize, f32, Option<egui::ColorImage>);

/// Where in the text: page and glyph.
type Spot = (usize, usize);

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
    /// Scroll there next frame (screen points from the top).
    scroll_to: Option<f32>,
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
}

/// The viewer's state: on or off, the tabs shown as text, and each tab's
/// document.
pub struct Pdfs {
    /// View > PDF Viewer.
    pub enabled: bool,
    pub as_text: HashSet<u64>,
    views: HashMap<u64, View>,
}

impl Default for Pdfs {
    fn default() -> Self {
        Pdfs {
            enabled: true,
            as_text: HashSet::new(),
            views: HashMap::new(),
        }
    }
}

/// Whether tab `index` shows its PDF rather than its text.
pub fn shows(app: &App, index: usize) -> bool {
    let tab = &app.tabs[index];
    app.pdfs.enabled
        && !app.pdfs.as_text.contains(&tab.id)
        && !tab.doc.is_dirty()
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
    if let Some(p) = &doc.path {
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
    Ok(Doc {
        pdf: Arc::new(pdf),
        sizes,
        bytes: len,
        title,
        version,
    })
}

/// A PDF text string: UTF-16 with a byte order mark, UTF-8 with one, or
/// PDFDocEncoding (close enough to Latin-1).
pub fn pdf_string(b: &[u8]) -> String {
    if let Some(rest) = b.strip_prefix(&[0xFE, 0xFF]) {
        let units: Vec<u16> = rest
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| u16::from_be_bytes(*c))
            .collect();
        return String::from_utf16_lossy(&units);
    }
    if let Some(rest) = b.strip_prefix(&[0xEF, 0xBB, 0xBF]) {
        return String::from_utf8_lossy(rest).into_owned();
    }
    b.iter().map(|&c| c as char).collect()
}

fn ensure(app: &mut App, index: usize) {
    let tab = &app.tabs[index];
    let (id, rev) = (tab.id, tab.doc.revision());
    if app.pdfs.views.get(&id).is_some_and(|v| v.revision == rev) {
        return;
    }
    let doc = open(bytes_of(app, index));
    let old = app.pdfs.views.remove(&id);
    let pages = doc.as_ref().map(|d| d.sizes.len()).unwrap_or(0);
    let current = old
        .as_ref()
        .map(|v| v.current.min(pages.saturating_sub(1)))
        .unwrap_or(0);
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
            scroll_to: old.is_some().then_some(-(current as f32)),
            scroll: egui::Vec2::ZERO,
            page_field: (current + 1).to_string(),
            page_field_focus: false,
            search: old.as_ref().map(|v| v.search.clone()).unwrap_or_default(),
            search_focus: false,
            matches: Vec::new(),
            match_index: 0,
            searched: (String::new(), 0),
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
        self.scroll_to = Some(-(self.current as f32));
    }

    fn set_zoom(&mut self, zoom: Zoom) {
        self.zoom = zoom;
        // keep the same page in view
        self.scroll_to = Some(-(self.current as f32));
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
        if first_new && !self.matches.is_empty() {
            self.match_index = self
                .matches
                .iter()
                .position(|m| m.0 >= self.current)
                .unwrap_or(0);
            self.reveal_match();
        }
        self.searched.1 < n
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
        // a page number and where on it (PDF points), resolved in show()
        self.scroll_to = Some(-(p as f32) - (y / 100_000.0).min(0.99));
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
    let Some(v) = app.pdfs.views.get_mut(&tab_id) else {
        return;
    };
    let n = v.page_count();
    match id {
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
    let area = Rect::from_min_max(pos2(full.left(), header.bottom() + 1.0), full.max);
    let mut command = None;
    let focused = index == app.active && !app.palette.open;
    let ctx = ui.ctx().clone();
    let selection_color = t.selection.gamma_multiply(0.45);
    let match_color = Color32::from_rgba_unmultiplied(255, 200, 0, 90);
    let Some(v) = app.pdfs.views.get_mut(&tab_id) else {
        return;
    };
    receive(v, &ctx, tab_id);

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

    // the search goes on through the pages
    if v.search_step() {
        ctx.request_repaint();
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
                    let l = ui.weak(info);
                    if let Some(title) = title {
                        l.on_hover_text(title);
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

    // where to scroll: a page (negative numbers) or kept in place when
    // the zoom changed
    let mut offset = None;
    if let Some(s) = v.scroll_to.take() {
        if s <= 0.0 {
            let p = (-s).floor() as usize;
            let within = (-s).fract() * 100_000.0;
            if let Some(top) = tops.get(p) {
                let y = if within > 0.0 {
                    top + within * POINTS * zoom - area.height() / 3.0
                } else {
                    top - GAP
                };
                offset = Some(vec2(v.scroll.x, y.max(0.0)));
            }
        } else {
            offset = Some(vec2(v.scroll.x, s));
        }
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
                        for g in &text.glyphs[*s..*e] {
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
        if resp.clicked() {
            clicked_off = true;
        }
        if resp.double_clicked() {
            if let Some(p) = pointer {
                word_at = spot_at(v, p);
            }
        }
        if resp.hovered() {
            ctx.set_cursor_icon(egui::CursorIcon::Text);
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

    let keys_free = ctx.memory(|m| m.focused().is_none_or(|f| Some(f) == page_id));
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
    if let Some(id) = command {
        if index != app.active {
            app.activate(index);
        }
        app.pending_commands.push(id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A one-page PDF with "Hello PDF" and a second line, built by hand.
    pub fn sample() -> Vec<u8> {
        let content = b"BT /F1 24 Tf 72 720 Td (Hello PDF) Tj 0 -40 Td (Second line) Tj ET";
        let objects = [
            "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
            "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_string(),
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 4 0 R /Resources << /Font << /F1 5 0 R >> >> >>".to_string(),
            format!(
                "<< /Length {} >>\nstream\n{}\nendstream",
                content.len(),
                String::from_utf8_lossy(content)
            ),
            "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_string(),
        ];
        let mut out = b"%PDF-1.4\n".to_vec();
        let mut offsets = Vec::new();
        for (i, o) in objects.iter().enumerate() {
            offsets.push(out.len());
            out.extend(format!("{} 0 obj\n{}\nendobj\n", i + 1, o).as_bytes());
        }
        let xref = out.len();
        out.extend(format!("xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1).as_bytes());
        for o in offsets {
            out.extend(format!("{o:010} 00000 n \n").as_bytes());
        }
        out.extend(
            format!(
                "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n",
                objects.len() + 1
            )
            .as_bytes(),
        );
        out
    }

    #[test]
    fn pdf_by_name() {
        assert!(is_pdf(Path::new("a.PDF")));
        assert!(is_pdf(Path::new("dir/manual.pdf")));
        assert!(!is_pdf(Path::new("a.txt")));
        assert!(!is_pdf(Path::new("pdf")));
    }

    #[test]
    fn opens_renders_and_reads_text() {
        let doc = open(sample()).unwrap();
        assert_eq!(doc.sizes, vec![(612.0, 792.0)]);
        assert_eq!(doc.version, "1.4");
        let img = render_page(&doc.pdf, 0, 0.5).unwrap();
        assert_eq!(img.resolution(), [306, 396]);
        // white paper, some dark text
        assert!(img.pixels().iter().any(|p| p.r() < 100));
        assert!(img.pixels().iter().filter(|p| p.r() > 250).count() > img.pixels().len() / 2);
        let text = page_text(&doc.pdf, 0);
        assert_eq!(text.text(0, text.glyphs.len()), "Hello PDF\nSecond line");
        // "Hello" sits 72 points from the top of the page's text, 72 in
        let h = &text.glyphs[0];
        assert!((h.rect.left() - 72.0).abs() < 1.0, "{:?}", h.rect);
        // most of it above the baseline
        assert!(
            h.rect.top() < 60.0 && h.rect.bottom() > 72.0,
            "{:?}",
            h.rect
        );
        assert!(h.rect.bottom() < 78.0, "{:?}", h.rect);
        assert_eq!(text.find("pdf"), vec![(6, 9)]);
        assert_eq!(text.find("line"), vec![(16, 20)]);
        // the pointer over "PDF" picks its glyphs
        let p = text.glyphs[6].rect.center();
        assert_eq!(text.hit(p).map(|h| h.0), Some(6));
        assert!(open(b"not a pdf".to_vec()).is_err());
    }

    #[test]
    fn zooms() {
        assert_eq!(zoom_step(1.0, true), 1.1);
        assert_eq!(zoom_step(1.0, false), 0.9);
        assert_eq!(zoom_step(8.0, true), 8.0);
        let area = vec2(1200.0, 800.0);
        // a portrait page: its width, but not past 125%
        let z = resolve_zoom(Zoom::Auto, 612.0, 792.0, area);
        assert!((z - 1.25).abs() < 1e-3, "{z}");
        let w = resolve_zoom(Zoom::Width, 612.0, 792.0, area);
        assert!((w * 612.0 * POINTS - (1200.0 - 2.0 * GAP)).abs() < 1.0);
        let p = resolve_zoom(Zoom::Page, 612.0, 792.0, area);
        assert!((p * 792.0 * POINTS - (800.0 - 2.0 * GAP)).abs() < 1.0);
        assert_eq!(resolve_zoom(Zoom::Scale(2.0), 612.0, 792.0, area), 2.0);
    }

    #[test]
    fn pdf_strings() {
        assert_eq!(pdf_string(b"Plain"), "Plain");
        assert_eq!(pdf_string(&[0xFE, 0xFF, 0, b'H', 0, b'i']), "Hi");
    }
}
