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
//! For reviewing: a panel with the table of contents, the comments and
//! small pictures of the pages ([`side`]); links, marks, comments and form fields over the pages
//! ([`review`]). A change goes to the end of the file as the format has it
//! ([`write`]) and is an edit of the document like any other: it is saved
//! with Ctrl+S, and Ctrl+Z undoes it.
//!
//! "Edit PDF" ([`edit`]) changes the pages themselves: their lines of text
//! and pictures ([`retext`]), text boxes and drawings ([`draw`]), and which
//! pages there are ([`pages`]). "Crop" shows less of them ([`cut`]). What was deleted stays in the file, before
//! the change, until a clean copy is saved.
//!
//! The pages are drawn on threads of their own ([`paint`]), at a high zoom
//! only the part that is in view.

pub mod arrange;
mod change;
mod content;
mod cut;
mod draw;
mod edit;
mod embed;
mod look;
mod order;
mod pages;
mod paint;
pub mod reader;
mod retext;
mod review;
mod side;
mod spoken;
#[cfg(test)]
pub mod tests;
mod thumbs;
mod write;

use crate::app::App;
use crate::scroll_menu::ResponseExt as _;
use crate::wrap_bar::{self, Bar};
use content::{Extras, Goal, Note};
use draw::Shape;
use edit::PageAction;
use egui::{pos2, vec2, Color32, Rect, Sense, Stroke, Ui};
use hayro::hayro_syntax::object::ObjectIdentifier;
use look::Markup;
use paint::{Paper, Wanted};
use reader::Doc;
use review::{Card, Edit, Subject, Tool, Typing};
use side::{Picked, Side};
use std::collections::{HashMap, HashSet};
use std::path::Path;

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
pub const CMD_PDF_THUMBNAILS: i32 = 933_109;
pub const CMD_PDF_EDIT: i32 = 933_110;
pub const CMD_PDF_TEXT_BOX: i32 = 933_111;
pub const CMD_PDF_PEN: i32 = 933_112;
pub const CMD_PDF_LINE: i32 = 933_113;
pub const CMD_PDF_ARROW: i32 = 933_114;
pub const CMD_PDF_RECTANGLE: i32 = 933_115;
pub const CMD_PDF_ELLIPSE: i32 = 933_116;
pub const CMD_PDF_PICTURE: i32 = 933_117;
pub const CMD_PDF_ROTATE_RIGHT: i32 = 933_118;
pub const CMD_PDF_ROTATE_LEFT: i32 = 933_119;
pub const CMD_PDF_DELETE_PAGE: i32 = 933_120;
pub const CMD_PDF_DUPLICATE_PAGE: i32 = 933_121;
pub const CMD_PDF_BLANK_PAGE: i32 = 933_122;
pub const CMD_PDF_INSERT_PAGES: i32 = 933_123;
pub const CMD_PDF_EXTRACT_PAGE: i32 = 933_124;
pub const CMD_PDF_CLEAN_COPY: i32 = 933_125;
pub const CMD_PDF_ONE_PAGE: i32 = 933_126;
pub const CMD_PDF_TWO_PAGES: i32 = 933_127;
pub const CMD_PDF_COVER: i32 = 933_128;
pub const CMD_PDF_PAPER_ORIGINAL: i32 = 933_129;
pub const CMD_PDF_PAPER_SEPIA: i32 = 933_130;
pub const CMD_PDF_PAPER_DARK: i32 = 933_131;
pub const CMD_PDF_CROP: i32 = 933_132;
pub const CMD_PDF_UNCROP: i32 = 933_133;
pub const CMD_PDF_CURSOR: i32 = 933_134;

pub fn handles(id: i32) -> bool {
    (CMD_PDF_VIEWER..=CMD_PDF_SELECT_ALL).contains(&id)
        || (CMD_PDF_CONTENTS..=CMD_PDF_CURSOR).contains(&id)
}

/// Ctrl+F7: F7, the key of browsers for it, is Notepad++'s.
pub fn default_key(id: i32) -> Option<egui::KeyboardShortcut> {
    use egui::{Key, KeyboardShortcut, Modifiers};
    (id == CMD_PDF_CURSOR).then(|| KeyboardShortcut::new(Modifiers::CTRL, Key::F7))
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
        ("PDF: Page Thumbnails", CMD_PDF_THUMBNAILS),
        ("PDF: Highlight", CMD_PDF_HIGHLIGHT),
        ("PDF: Underline", CMD_PDF_UNDERLINE),
        ("PDF: Strikethrough", CMD_PDF_STRIKEOUT),
        ("PDF: Add Comment", CMD_PDF_COMMENT),
        ("PDF: Next Comment", CMD_PDF_NEXT_COMMENT),
        ("PDF: Previous Comment", CMD_PDF_PREV_COMMENT),
        ("PDF: Back to Before the Link", CMD_PDF_BACK),
        ("PDF: Edit Text, Pictures and Pages", CMD_PDF_EDIT),
        ("PDF: Add Text Box", CMD_PDF_TEXT_BOX),
        ("PDF: Draw with the Pen", CMD_PDF_PEN),
        ("PDF: Draw Line", CMD_PDF_LINE),
        ("PDF: Draw Arrow", CMD_PDF_ARROW),
        ("PDF: Draw Rectangle", CMD_PDF_RECTANGLE),
        ("PDF: Draw Ellipse", CMD_PDF_ELLIPSE),
        ("PDF: Insert Picture...", CMD_PDF_PICTURE),
        ("PDF: Rotate Page Right", CMD_PDF_ROTATE_RIGHT),
        ("PDF: Rotate Page Left", CMD_PDF_ROTATE_LEFT),
        ("PDF: Crop Pages", CMD_PDF_CROP),
        ("PDF: Remove Crop of All Pages", CMD_PDF_UNCROP),
        ("PDF: Text Cursor", CMD_PDF_CURSOR),
        ("PDF: Delete Page", CMD_PDF_DELETE_PAGE),
        ("PDF: Duplicate Page", CMD_PDF_DUPLICATE_PAGE),
        ("PDF: Insert Blank Page", CMD_PDF_BLANK_PAGE),
        ("PDF: Insert Pages from PDF...", CMD_PDF_INSERT_PAGES),
        ("PDF: Extract Page...", CMD_PDF_EXTRACT_PAGE),
        ("PDF: Save Clean Copy...", CMD_PDF_CLEAN_COPY),
        ("PDF: One Page", CMD_PDF_ONE_PAGE),
        ("PDF: Two Pages Side by Side", CMD_PDF_TWO_PAGES),
        ("PDF: Two Pages with Cover", CMD_PDF_COVER),
        ("PDF: Original Colours", CMD_PDF_PAPER_ORIGINAL),
        ("PDF: Sepia Pages", CMD_PDF_PAPER_SEPIA),
        ("PDF: Dark Pages", CMD_PDF_PAPER_DARK),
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
/// A page larger than this, in pixels, is not drawn whole: only what is in
/// view, over a picture of it with a third of that.
const WHOLE: f32 = 6e6;

/// The most a page is enlarged.
const MOST: f32 = 32.0;
/// The zoom steps: 10% to 3200%.
const STEPS: &[f32] = &[
    0.1, 0.25, 0.33, 0.5, 0.67, 0.75, 0.8, 0.9, 1.0, 1.1, 1.25, 1.5, 1.75, 2.0, 2.5, 3.0, 4.0, 5.0,
    6.0, 8.0, 12.0, 16.0, 24.0, MOST,
];

/// The next zoom step up or down from `z`.
pub fn zoom_step(z: f32, up: bool) -> f32 {
    if up {
        STEPS
            .iter()
            .copied()
            .find(|s| *s > z + 1e-3)
            .unwrap_or(MOST)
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
    z.clamp(0.05, MOST)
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

/// A page's picture.
struct Rendered {
    texture: egui::TextureHandle,
    /// Pixels per PDF point. 0: the page looks different by now.
    scale: f32,
}

/// The part of a page that is in view, as sharp as the screen is.
struct Detail {
    texture: egui::TextureHandle,
    want: Wanted,
}

/// What was drawn, and its picture.
#[cfg(not(target_arch = "wasm32"))]
type Drawn = (Wanted, Option<egui::ColorImage>);

/// How the pages lie.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Spread {
    #[default]
    One,
    /// Two beside each other.
    Two,
    /// The same, but the first one is alone.
    Cover,
}

impl Spread {
    const ALL: [(Spread, &'static str); 3] = [
        (Spread::One, "one"),
        (Spread::Two, "two"),
        (Spread::Cover, "cover"),
    ];

    /// The pages of `count` that lie beside each other.
    fn rows(self, count: usize) -> impl Iterator<Item = std::ops::Range<usize>> {
        let mut from = 0;
        std::iter::from_fn(move || {
            let row = match self {
                Spread::One => 1,
                Spread::Cover if from == 0 => 1,
                _ => 2,
            };
            let at = from..(from + row).min(count);
            from = at.end;
            (!at.is_empty()).then_some(at)
        })
    }
}

/// How a page changed.
enum Reach {
    /// Something over this page.
    Over(usize),
    /// A form field that is on this page.
    Fields(usize),
    /// What is on this page itself.
    Text(usize),
    /// Which pages there are: for each the one it was, and the one to show.
    /// None: they were turned.
    Pages(Option<(Vec<Option<usize>>, usize)>),
}

/// Where in the text: page and glyph.
type Spot = (usize, usize);

/// Where to scroll.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Target {
    /// To the top of a page.
    Page(usize),
    /// To so many PDF points down a page: with that near the top of the
    /// window.
    Place(usize, f32),
    /// To a place on a page, with some of what is above it.
    Match(usize, Rect),
}

/// The viewer of one tab.
struct View {
    revision: u64,
    doc: Result<Doc, String>,
    /// The file was closed while the tab is not on screen, and had so many
    /// pages.
    closed: Option<usize>,
    zoom: Zoom,
    /// What it came to last frame.
    resolved: f32,
    pages: HashMap<usize, Rendered>,
    details: HashMap<usize, Detail>,
    /// What is being drawn (desktop: on other threads).
    pending: Vec<Wanted>,
    /// The colours of the pages, and how they lie.
    paper: Paper,
    /// The longest side of a picture that can be shown.
    side: u32,
    spread: Spread,
    /// The tools that change the pages.
    edit: edit::Editing,
    /// The frame to crop pages with.
    crop: Option<cut::Crop>,
    /// Pages that could not be drawn.
    unreadable: HashSet<usize>,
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
    /// Where in the window the pointer zooms: that stays where it is.
    zoom_at: Option<egui::Vec2>,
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
    /// The small pictures in the panel.
    thumbs: thumbs::Thumbs,
    /// The text of all pages, for a screen reader and the cursor.
    spoken: spoken::Spoken,
}

/// A file that is being opened, of a revision of the document.
struct Opening {
    revision: u64,
    doc: std::sync::mpsc::Receiver<Result<Doc, String>>,
}

/// How long the window waits for a file to open before it says that it does.
#[cfg(not(target_arch = "wasm32"))]
const PATIENCE: std::time::Duration = std::time::Duration::from_millis(250);

/// The viewer's state: on or off, the tabs shown as text, and each tab's
/// document.
pub struct Pdfs {
    /// View > PDF Viewer.
    pub enabled: bool,
    pub as_text: HashSet<u64>,
    views: HashMap<u64, View>,
    /// Those being opened.
    opening: HashMap<u64, Opening>,
    /// Whether the panel with the contents, comments and thumbnails is open. None:
    /// where the file asks for it.
    pub sidebar: Option<bool>,
    side: Side,
    side_width: f32,
    pub paper: Paper,
    pub spread: Spread,
    /// The arrow keys move a cursor through the text of the pages.
    pub cursor: bool,
    /// What is drawn on pages next.
    ink: edit::Ink,
    mail: edit::Mail,
    /// The passwords typed for the files of tabs.
    passwords: HashMap<u64, String>,
    /// The colour to mark with (crate::pdf_view::review::COLOURS).
    colour: usize,
    seen: crate::textures::Seen,
}

impl Default for Pdfs {
    fn default() -> Self {
        Pdfs {
            enabled: true,
            as_text: HashSet::new(),
            views: HashMap::new(),
            opening: HashMap::new(),
            sidebar: None,
            side: Side::Contents,
            side_width: 280.0,
            paper: Paper::default(),
            spread: Spread::default(),
            cursor: false,
            ink: Default::default(),
            mail: Default::default(),
            passwords: HashMap::new(),
            colour: 0,
            seen: Default::default(),
        }
    }
}

/// Whether tab `index` shows its PDF rather than its text.
pub fn shows(app: &App, index: usize) -> bool {
    let tab = &app.tabs[index];
    app.pdfs.enabled && !app.pdfs.as_text.contains(&tab.id) && is_pdf(tab.kind_path())
}

/// Whether the active tab shows a PDF.
pub fn active(app: &App) -> bool {
    !app.tabs.is_empty()
        && shows(
            app,
            crate::views::document_index(app, app.active.min(app.tabs.len() - 1)),
        )
}

/// Reads the bytes of tab `index`, on any thread: the file can be on a slow
/// drive.
fn source(app: &App, index: usize) -> impl FnOnce() -> Vec<u8> + Send + 'static {
    let doc = &app.tabs[index].doc;
    let (text, encoding) = (doc.frozen_text(), doc.encoding);
    let path = doc.path.clone().filter(|_| !doc.is_dirty());
    move || {
        #[cfg(test)]
        path.iter().for_each(|p| crate::opening::tests::be_slow(p));
        let on_disk = path.filter(|_| !crate::platform::IS_WEB);
        let read = on_disk.and_then(|p| std::fs::read(p).ok());
        read.unwrap_or_else(|| nex_core::encode(&text.into_text(), encoding))
    }
}

/// The file of tab `index`, opened at once, or on a thread when it takes
/// longer: None until then.
fn opened(app: &mut App, index: usize, id: u64, rev: u64) -> Option<Result<Doc, String>> {
    let known = app.pdfs.opening.get(&id);
    let new = known.is_none_or(|o| o.revision != rev);
    if new {
        let (send, doc) = std::sync::mpsc::channel();
        let bytes = source(app, index);
        let password = app.pdfs.passwords.get(&id).cloned().unwrap_or_default();
        let work = move || {
            let _ = send.send(Doc::open_with(bytes(), &password));
        };
        #[cfg(target_arch = "wasm32")]
        work();
        #[cfg(not(target_arch = "wasm32"))]
        std::thread::spawn(work);
        app.pdfs.opening.insert(id, Opening { revision: rev, doc });
    }
    #[cfg(not(target_arch = "wasm32"))]
    let patience = app.opening.patience(PATIENCE);
    let doc = &app.pdfs.opening[&id].doc;
    #[cfg(not(target_arch = "wasm32"))]
    let doc = match new {
        true => doc.recv_timeout(patience).ok(),
        false => doc.try_recv().ok(),
    };
    #[cfg(target_arch = "wasm32")]
    let doc = doc.try_recv().ok();
    if doc.is_some() {
        app.pdfs.opening.remove(&id);
    }
    doc
}

fn ensure(app: &mut App, index: usize) {
    let tab = &app.tabs[index];
    let (id, rev) = (tab.id, tab.doc.revision());
    let view = app.pdfs.views.get(&id);
    if view.is_some_and(|v| v.revision == rev && v.closed.is_none()) {
        return;
    }
    let Some(doc) = opened(app, index, id, rev) else {
        return;
    };
    let mut old = app.pdfs.views.remove(&id);
    if let (Some(v), Ok(new)) = (&mut old, &doc) {
        if v.closed.unwrap_or_else(|| v.page_count()) == new.sizes.len() {
            // changed, undone or written anew: all else stays as it was
            let mut v = old.unwrap();
            if v.closed.take().is_some() && v.revision == rev {
                v.doc = doc;
                app.pdfs.views.insert(id, v);
                return;
            }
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
            closed: None,
            zoom: old.as_ref().map(|v| v.zoom).unwrap_or(Zoom::Auto),
            resolved: 1.0,
            pages: HashMap::new(),
            details: HashMap::new(),
            pending: Vec::new(),
            side: MAX_SIDE as u32,
            paper: app.pdfs.paper,
            spread: app.pdfs.spread,
            edit: Default::default(),
            crop: None,
            unreadable: HashSet::new(),
            #[cfg(not(target_arch = "wasm32"))]
            done: std::sync::mpsc::channel(),
            text: (0..pages).map(|_| None).collect(),
            selection: None,
            current,
            zoom_at: None,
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
            thumbs: Default::default(),
            spoken: Default::default(),
        },
    );
}

/// How many bytes [`free`] would give back of tab `id`.
#[cfg(not(target_arch = "wasm32"))]
pub fn weight(app: &App, id: u64) -> usize {
    app.pdfs.views.get(&id).map_or(0, View::weight)
}

/// Lets go of the pages of tab `id`, which is not on screen, and closes its
/// file (crate::sleep). It is opened again where it was.
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
pub fn free(app: &mut App, id: u64) {
    let clean = app.tabs.iter().any(|t| t.id == id && !t.doc.is_dirty());
    if let Some(v) = app.pdfs.views.get_mut(&id) {
        v.free(clean);
    }
}

/// Where each page is and the content's size, in screen points, at `zoom`:
/// from the middle of the content, and from its top.
fn layout(sizes: &[(f32, f32)], zoom: f32, spread: Spread) -> (Vec<egui::Pos2>, egui::Vec2) {
    let k = POINTS * zoom;
    let half = GAP / 4.0;
    let mut places = Vec::with_capacity(sizes.len());
    let mut y = GAP;
    let mut widest: f32 = 0.0;
    for row in spread.rows(sizes.len()) {
        let mut high: f32 = 0.0;
        for i in row.clone() {
            let (w, h) = (sizes[i].0 * k, sizes[i].1 * k);
            // a page on its own in a book is on the right
            let right = i > row.start || (spread == Spread::Cover && i == 0);
            let x = match spread {
                Spread::One => -w / 2.0,
                _ if right => half,
                _ => -half - w,
            };
            places.push(pos2(x, y));
            high = high.max(h);
            widest = widest.max(match spread {
                Spread::One => w,
                _ => 2.0 * (w + half),
            });
        }
        y += high + GAP;
    }
    (places, vec2(widest + 2.0 * GAP, y))
}

/// Where to scroll to when the pages get `times` as large, so that what is at
/// `still` in the window stays there. `old` and `new`: how the pages lie.
fn kept(
    scroll: egui::Vec2,
    still: egui::Vec2,
    window: egui::Vec2,
    old: (&[egui::Pos2], egui::Vec2),
    new: (&[egui::Pos2], egui::Vec2),
    times: f32,
) -> egui::Vec2 {
    let middle = |content: egui::Vec2| content.x.max(window.x) / 2.0;
    let x = (scroll.x + still.x - middle(old.1)) * times + middle(new.1);
    // (what is between the pages keeps its height)
    let at = scroll.y + still.y;
    let page = old.0.partition_point(|p| p.y <= at).saturating_sub(1);
    let y = match (old.0.get(page), new.0.get(page)) {
        (Some(a), Some(b)) => b.y + (at - a.y) * times,
        _ => at * times,
    };
    (vec2(x, y) - still).max(egui::Vec2::ZERO)
}

impl View {
    /// Whether nothing is being written or marked in it.
    fn rests(&self) -> bool {
        self.card.is_none()
            && self.typing.is_none()
            && self.selection.is_none()
            && self.edit.rests()
            && self.crop.is_none()
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn weight(&self) -> usize {
        let pages = self.pages.values();
        let textures = pages.map(|r| &r.texture);
        let pictures: usize = textures
            .chain(self.details.values().map(|d| &d.texture))
            .map(|t| 4 * t.resolution()[0] * t.resolution()[1])
            .sum();
        // twice: the process that reads it has the file too
        let file = self.doc.as_ref().map_or(0, |d| 2 * d.data.len());
        pictures + self.thumbs.weight() + if self.rests() { file } else { 0 }
    }

    fn free(&mut self, close: bool) {
        self.pages.clear();
        self.details.clear();
        self.pending.clear();
        self.edit.changed(None);
        self.thumbs = Default::default();
        #[cfg(not(target_arch = "wasm32"))]
        {
            // those being drawn come too late
            self.done = std::sync::mpsc::channel();
        }
        if close && self.rests() && self.doc.is_ok() {
            self.closed = Some(self.page_count());
            self.doc = Err(String::new());
            self.text.fill_with(|| None);
            self.spoken = Default::default();
        }
    }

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

    /// Takes in the document as it is after a change. None: anything may
    /// look different.
    fn renew(&mut self, doc: Doc, reach: Option<Reach>) {
        let count = doc.sizes.len();
        self.doc = Ok(doc);
        // the old pictures show until the new ones are there, and those
        // being drawn come too late
        self.pending.clear();
        self.unreadable.clear();
        #[cfg(not(target_arch = "wasm32"))]
        {
            self.done = std::sync::mpsc::channel();
        }
        match reach {
            Some(Reach::Over(p)) => {
                self.thumbs.changed(Some(p));
                self.changed(p);
                return;
            }
            Some(Reach::Text(p)) => {
                self.thumbs.changed(Some(p));
                self.changed(p);
                self.edit.changed(Some(p));
                if let Some(t) = self.text.get_mut(p) {
                    *t = None;
                }
            }
            Some(Reach::Pages(Some((from, here)))) => {
                // the pictures there are go along
                let old = |to: usize| from.get(to).copied().flatten();
                let mut pages = HashMap::new();
                for i in 0..count {
                    let known = old(i).and_then(|o| self.pages.remove(&o));
                    if let Some(r) = known {
                        pages.insert(i, r);
                    }
                }
                self.pages = pages;
                self.details.clear();
                self.thumbs.reorder(&from);
                self.anew(count);
                self.go_to_page(here);
            }
            _ => {
                self.thumbs.changed(None);
                self.stale();
                self.anew(count);
            }
        }
        self.selection = None;
        self.matches.clear();
        self.searched.1 = 0;
        self.quiet = true;
    }

    /// Everything that was read of the pages has to be read again.
    fn anew(&mut self, count: usize) {
        self.extras.clear();
        self.scanned = 0;
        self.text.clear();
        self.text.resize_with(count, || None);
        self.edit.changed(None);
    }

    /// All pages have to be drawn again.
    fn stale(&mut self) {
        self.pages.values_mut().for_each(|r| r.scale = 0.0);
        self.details.clear();
        self.unreadable.clear();
    }

    /// Page `i` looks different now.
    fn changed(&mut self, i: usize) {
        if let Some(r) = self.pages.get_mut(&i) {
            r.scale = 0.0;
        }
        self.details.remove(&i);
        self.extras.remove(&i);
        self.read_extras(i);
    }

    /// How many pages the next one is on.
    fn step(&self) -> usize {
        match self.spread {
            Spread::One => 1,
            Spread::Cover if self.current == 0 => 1,
            _ => 2,
        }
    }

    /// Reads the links, comments and fields of page `i` if not read yet.
    fn read_extras(&mut self, i: usize) {
        let Ok(doc) = &self.doc else {
            return;
        };
        self.extras.entry(i).or_insert_with(|| doc.extras(i));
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
            self.scroll_to = Some(Target::Match(page, c.at));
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
        let (at, _) = layout(&doc.sizes, self.resolved, self.spread);
        let y = self.scroll.y + GAP;
        let mut page = at.iter().rposition(|p| p.y <= y + 1.0).unwrap_or(0);
        while page > 0 && at[page - 1].y == at[page].y {
            page -= 1;
        }
        (page, ((y - at[page].y) / (POINTS * self.resolved)).max(0.0))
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
        // (a step keeps the middle of the window where it is)
        if !matches!(zoom, Zoom::Scale(_)) {
            self.scroll_to = Some(Target::Page(self.current));
        }
    }

    /// Reads the text of page `i` if not read yet.
    fn read_text(&mut self, i: usize) {
        let Ok(doc) = &self.doc else {
            return;
        };
        if i < self.text.len() && self.text[i].is_none() {
            self.text[i] = Some(doc.text(i));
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
        self.read_text(p);
        self.selection = Some(((p, s), (p, e)));
        self.current = p;
        self.page_field = (p + 1).to_string();
        let at = self.text[p]
            .as_ref()
            .and_then(|t| t.lines(s, e).first().copied())
            .unwrap_or(Rect::ZERO);
        self.scroll_to = Some(Target::Match(p, at));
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
            if !is_pdf(app.tabs[index].kind_path()) {
                app.notify(ctx, "The document is not a PDF file");
            }
            return;
        }
        _ => {}
    }
    let shown = crate::views::document_index(app, index);
    match id {
        CMD_PDF_ONE_PAGE => app.pdfs.spread = Spread::One,
        CMD_PDF_TWO_PAGES => app.pdfs.spread = Spread::Two,
        CMD_PDF_COVER => app.pdfs.spread = Spread::Cover,
        CMD_PDF_PAPER_ORIGINAL => app.pdfs.paper = Paper::Original,
        CMD_PDF_PAPER_SEPIA => app.pdfs.paper = Paper::Sepia,
        CMD_PDF_PAPER_DARK => app.pdfs.paper = Paper::Dark,
        CMD_PDF_CURSOR if !active(app) => {
            app.notify(ctx, "The document is not a PDF file");
            return;
        }
        CMD_PDF_CURSOR => {
            app.pdfs.cursor = !app.pdfs.cursor;
            let on = if app.pdfs.cursor { "on" } else { "off" };
            app.notify(ctx, crate::said!("Text cursor {on}"));
            return;
        }
        CMD_PDF_PICTURE => return edit::pick_picture(app, ctx, shown),
        CMD_PDF_CLEAN_COPY => return edit::save_as(app, ctx, shown, None),
        _ => {}
    }
    let current = app.pdfs.views.get(&tab_id).map_or(0, |v| v.current);
    let action = match id {
        CMD_PDF_ROTATE_RIGHT => Some(PageAction::Turn(vec![current], 90)),
        CMD_PDF_ROTATE_LEFT => Some(PageAction::Turn(vec![current], -90)),
        CMD_PDF_DELETE_PAGE => Some(PageAction::Delete(vec![current])),
        CMD_PDF_DUPLICATE_PAGE => Some(PageAction::Duplicate(vec![current])),
        CMD_PDF_BLANK_PAGE => Some(PageAction::Blank(current)),
        CMD_PDF_INSERT_PAGES => Some(PageAction::Insert(current)),
        CMD_PDF_EXTRACT_PAGE => Some(PageAction::Extract(vec![current])),
        _ => None,
    };
    if let Some(action) = action {
        return edit::act(app, ctx, shown, action);
    }
    let shape = match id {
        CMD_PDF_TEXT_BOX => Some(Shape::Text),
        CMD_PDF_PEN => Some(Shape::Pen),
        CMD_PDF_LINE => Some(Shape::Line),
        CMD_PDF_ARROW => Some(Shape::Arrow),
        CMD_PDF_RECTANGLE => Some(Shape::Rectangle),
        CMD_PDF_ELLIPSE => Some(Shape::Ellipse),
        _ => None,
    };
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
        CMD_PDF_CONTENTS | CMD_PDF_COMMENTS | CMD_PDF_THUMBNAILS => {
            let side = Side::of_command(id);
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
        // (while pages are cropped, on to the other tools)
        CMD_PDF_EDIT => v.show_tools(!v.edit.on || v.tool == Tool::Crop),
        CMD_PDF_CROP if v.tool == Tool::Crop => cut::stop(v),
        CMD_PDF_CROP => cut::start(v, &[v.current]),
        CMD_PDF_UNCROP => {
            review::apply(app, ctx, shown, Edit::Uncrop((0..n).collect()));
        }
        _ if shape.is_some() => v.take_up(Tool::Draw(shape.unwrap())),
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
        CMD_PDF_NEXT_PAGE => v.go_to_page((v.current + v.step()).min(n.saturating_sub(1))),
        CMD_PDF_PREV_PAGE => v.go_to_page(v.current.saturating_sub(v.step())),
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

/// Sees to it that `doc`, which holds a file as text, gives its `bytes` back:
/// not in every encoding are that the same bytes again. True when it had to
/// be read anew for that.
pub fn holds(doc: &mut nex_core::Document, bytes: &[u8]) -> Result<bool, String> {
    if doc.to_bytes() == bytes {
        return Ok(false);
    }
    if doc.is_dirty() {
        return Err("its text cannot hold it".into());
    }
    let latin = nex_core::Encoding::CodePage(1252);
    let mut new = nex_core::Document::from_bytes_as(bytes, Some(latin));
    if new.to_bytes() != bytes {
        return Err("its text cannot hold it".into());
    }
    new.path = doc.path.clone();
    new.goes_on_from(doc);
    *doc = new;
    Ok(true)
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
    if v.revision != tab.doc.revision() {
        return Err("it is still being opened".into());
    }
    let file = v.doc.as_ref().map_err(|e| e.clone())?.data.clone();
    if v.exact {
        return Ok(());
    }
    if holds(&mut tab.doc, &file)? {
        v.revision = tab.doc.revision();
    }
    v.exact = true;
    Ok(())
}

/// Puts `added` at the end of the PDF of tab `index`, as one undo step.
fn append(app: &mut App, index: usize, added: &str, reach: Reach) -> Result<(), String> {
    let tab = &mut app.tabs[index];
    let v = app.pdfs.views.get_mut(&tab.id).ok_or("it is not open")?;
    let old = v.doc.as_ref().map_err(|e| e.clone())?;
    if !added.is_ascii() {
        return Err("the change could not be written".into());
    }
    let new = old.with(added.as_bytes())?;
    let page = match &reach {
        Reach::Over(p) | Reach::Fields(p) | Reach::Text(p) => Some(*p),
        Reach::Pages(_) => None,
    };
    let sound = match &reach {
        Reach::Pages(Some((from, _))) => new.sizes.len() == from.len(),
        Reach::Pages(None) => new.sizes.len() == old.sizes.len(),
        _ => new.sizes == old.sizes,
    };
    if !sound {
        return Err("the file is damaged".into());
    }
    let doc = &mut tab.doc;
    let end = doc.len_chars();
    doc.begin_undo_group();
    doc.replace_range(end, end, added);
    doc.end_undo_group();
    v.revision = doc.revision();
    v.renew(new, Some(reach));
    if let Some(page) = page {
        v.read_extras(page);
    }
    Ok(())
}

/// A command changed the text behind the pages or the picture of tab `id`:
/// that would damage the file, so it is taken back. `before` is from [`guard`].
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
    app.notify(
        ctx,
        format!(
            "To edit the bytes of the {}, choose Open as Text",
            before.what
        ),
    );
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
    if let Some(edit) = edit::take_typed(v) {
        review::apply(app, ctx, index, edit);
        return;
    }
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
    /// What the tab shows.
    what: &'static str,
    tab: u64,
    revision: u64,
    encoding: nex_core::Encoding,
    text: nex_core::FrozenText,
}

/// What [`keep`] needs, when the active tab shows a PDF or a picture and `id`
/// is not a command that may change it.
pub fn guard(app: &App, id: i32) -> Option<Guard> {
    use crate::resources::cmd::*;
    if matches!(id, IDM_EDIT_UNDO | IDM_EDIT_REDO | IDM_FILE_RELOAD) {
        return None;
    }
    let what = match active(app) {
        true => "PDF",
        false if crate::image_view::guarded(app) => "picture",
        false => return None,
    };
    let tab = &app.tabs[app.active.min(app.tabs.len() - 1)];
    Some(Guard {
        what,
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

/// What that panel shows, for the settings: "contents", "comments" or
/// "thumbnails".
pub fn side_setting(app: &App) -> &'static str {
    app.pdfs.side.name()
}

/// "original", "sepia" or "dark".
pub fn paper_setting(app: &App) -> &'static str {
    match app.pdfs.paper {
        Paper::Original => "original",
        Paper::Sepia => "sepia",
        Paper::Dark => "dark",
    }
}

pub fn set_paper(app: &mut App, name: &str) {
    app.pdfs.paper = match name {
        "sepia" => Paper::Sepia,
        "dark" => Paper::Dark,
        _ => Paper::Original,
    };
}

/// "one", "two" or "cover".
pub fn spread_setting(app: &App) -> &'static str {
    let found = Spread::ALL.iter().find(|s| s.0 == app.pdfs.spread);
    found.map_or("one", |s| s.1)
}

pub fn set_spread(app: &mut App, name: &str) {
    let found = Spread::ALL.iter().find(|s| s.1 == name);
    app.pdfs.spread = found.map_or(Spread::One, |s| s.0);
}

pub fn set_side(app: &mut App, name: &str) {
    app.pdfs.side = Side::named(name);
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
        CMD_PDF_ONE_PAGE => app.pdfs.spread == Spread::One,
        CMD_PDF_TWO_PAGES => app.pdfs.spread == Spread::Two,
        CMD_PDF_COVER => app.pdfs.spread == Spread::Cover,
        CMD_PDF_PAPER_ORIGINAL => app.pdfs.paper == Paper::Original,
        CMD_PDF_PAPER_SEPIA => app.pdfs.paper == Paper::Sepia,
        CMD_PDF_PAPER_DARK => app.pdfs.paper == Paper::Dark,
        CMD_PDF_CURSOR => app.pdfs.cursor,
        CMD_PDF_AS_TEXT => app
            .tabs
            .get(app.active)
            .is_some_and(|t| app.pdfs.as_text.contains(&t.id)),
        CMD_PDF_CONTENTS | CMD_PDF_COMMENTS | CMD_PDF_THUMBNAILS => {
            let side = Side::of_command(id);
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
    if app.pdfs.views.is_empty() && app.pdfs.opening.is_empty() && app.pdfs.as_text.is_empty() {
        return;
    }
    let ids: HashSet<u64> = app.tabs.iter().map(|t| t.id).collect();
    app.pdfs.views.retain(|id, _| ids.contains(id));
    app.pdfs.opening.retain(|id, _| ids.contains(id));
    app.pdfs.as_text.retain(|id| ids.contains(id));
    app.pdfs.passwords.retain(|id, _| ids.contains(id));
    app.pdfs.views.values_mut().for_each(|v| v.thumbs.tidy());
    if app.pdfs.seen.lost() {
        for v in app.pdfs.views.values_mut() {
            v.pages.clear();
            v.details.clear();
            v.thumbs = Default::default();
        }
    }
}

/// Asks for a page, or a part of it, to be drawn.
fn request(v: &mut View, ctx: &egui::Context, tab_id: u64, want: Wanted) {
    let Ok(doc) = &v.doc else {
        return;
    };
    #[cfg(not(target_arch = "wasm32"))]
    {
        // a few at a time, each on its own thread
        if v.pending.len() >= 3 {
            return;
        }
        v.pending.push(want);
        let doc = doc.clone();
        let tx = v.done.0.clone();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let _ = tx.send((want, doc.draw(want)));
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
        v.pending.push(want);
        let img = doc.draw(want);
        put(v, ctx, tab_id, want, img);
        ctx.request_repaint();
    }
}

/// Takes in a picture of a page, or of a part of it.
fn put(
    v: &mut View,
    ctx: &egui::Context,
    tab_id: u64,
    want: Wanted,
    img: Option<egui::ColorImage>,
) {
    let i = want.page;
    let Some(img) = img else {
        v.unreadable.insert(i);
        return;
    };
    // (the colours were changed meanwhile)
    if want.paper != v.paper {
        return;
    }
    let whole = want == whole(want.page, want.size, want.paper);
    let name = match whole {
        true => format!("pdf-{tab_id}-{i}"),
        false => format!("pdf-part-{tab_id}-{i}"),
    };
    let texture = ctx.load_texture(name, img, egui::TextureOptions::LINEAR);
    if whole {
        let wide = v.doc.as_ref().map_or(1.0, |d| d.sizes[i].0).max(0.1);
        let scale = want.size[0] as f32 / wide;
        v.pages.insert(i, Rendered { texture, scale });
    } else {
        v.details.insert(i, Detail { texture, want });
    }
    v.edit.drawn(i);
}

fn whole(page: usize, size: [u32; 2], paper: Paper) -> Wanted {
    Wanted {
        paper,
        ..Wanted::whole(page, size)
    }
}

/// Takes in the pages drawn since last frame.
fn receive(v: &mut View, ctx: &egui::Context, tab_id: u64) {
    #[cfg(not(target_arch = "wasm32"))]
    while let Ok((want, img)) = v.done.1.try_recv() {
        v.pending.retain(|w| *w != want);
        put(v, ctx, tab_id, want, img);
    }
    #[cfg(target_arch = "wasm32")]
    {
        let _ = (ctx, tab_id);
        v.pending.clear();
    }
}

/// If a page of this size is drawn as one picture, no taller or wider than
/// `side`.
fn in_one(size: [u32; 2], side: u32) -> bool {
    size[0] as f32 * size[1] as f32 <= WHOLE && size.iter().all(|s| *s <= side)
}

/// What has to be drawn of page `i`, which has `size` pixels at the zoom and
/// of which `seen` is in view (from the left, the top, the right, the
/// bottom).
fn missing(v: &View, i: usize, size: [u32; 2], seen: [u32; 4]) -> Option<Wanted> {
    let area = size[0] as f32 * size[1] as f32;
    let have = v.pages.get(&i);
    let all = whole(i, size, v.paper);
    if in_one(size, v.side) {
        let resolution = have
            .filter(|r| r.scale > 0.0)
            .map(|r| r.texture.resolution());
        let same = resolution.is_some_and(|[w, h]| [w as u32, h as u32] == size);
        return (!same).then_some(all);
    }
    // first the whole page, not as sharp
    if have.is_none_or(|r| r.scale == 0.0) {
        let k = (WHOLE / 3.0 / area).sqrt();
        let most = v.side as f32 / size[0].max(size[1]) as f32;
        let small = size.map(|s| ((s as f32 * k.min(most)).round() as u32).max(1));
        return Some(whole(i, small, v.paper));
    }
    let [x0, y0, x1, y1] = seen;
    let (x1, y1) = (x1.min(x0 + v.side), y1.min(y0 + v.side));
    if x0 >= x1 || y0 >= y1 {
        return None;
    }
    if let Some(d) = v.details.get(&i).filter(|d| d.want.size == size) {
        let [x, y, w, h] = d.want.part;
        if x <= x0 && y <= y0 && x + w >= x1 && y + h >= y1 {
            return None;
        }
    }
    // some more around it, to scroll
    let grow = |a: u32, b: u32, most: u32| {
        let more = ((b - a) / 4).min((v.side - (b - a)) / 2);
        let from = a.saturating_sub(more);
        (from, (b + more).min(most) - from)
    };
    let (x, w) = grow(x0, x1, size[0]);
    let (y, h) = grow(y0, y1, size[1]);
    Some(Wanted {
        part: [x, y, w, h],
        ..all
    })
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
    let menu = review::swatch(ui, &crate::said!("Colour: {name}"), c, false);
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
    if ui
        .selectable_label(v.edit.on && v.tool != Tool::Crop, "Edit PDF")
        .on_hover_text("Change the text, pictures and pages, and draw on them")
        .clicked()
    {
        *command = Some(CMD_PDF_EDIT);
    }
    if ui
        .selectable_label(v.tool == Tool::Crop, "Crop")
        .on_hover_text("Choose the part of the pages to show")
        .clicked()
    {
        *command = Some(CMD_PDF_CROP);
    }
    picked
}

/// The height of a line of the bar with the tools.
const TOOLS: f32 = 32.0;

/// Asks for the password of the file, in the middle of `area`. `tried`: there
/// was one, and it is wrong.
fn ask_password(ui: &mut Ui, area: Rect, tab_id: u64, tried: bool) -> Option<String> {
    let place = Rect::from_center_size(area.center(), vec2(300.0, 110.0));
    let mut inner = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(place)
            .layout(egui::Layout::top_down(egui::Align::Center)),
    );
    let ui = &mut inner;
    let id = ui.scope_id().with(("pdf_password", tab_id));
    let mut text: String = ui.data(|d| d.get_temp(id)).unwrap_or_default();
    ui.label("This PDF is protected by a password.");
    ui.add_space(6.0);
    let field = ui.add(
        egui::TextEdit::singleline(&mut text)
            .id(id.with("field"))
            .password(true)
            .hint_text("Password")
            .desired_width(200.0),
    );
    // (before it gets the focus again)
    let enter = field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
    if ui.memory(|m| m.focused().is_none()) {
        field.request_focus();
    }
    ui.add_space(6.0);
    let open = ui
        .add_enabled(!text.is_empty(), egui::Button::new("Open"))
        .clicked();
    if tried {
        ui.weak("That password is wrong.");
    }
    if (open || enter) && !text.is_empty() {
        ui.data_mut(|d| d.remove::<String>(id));
        return Some(text);
    }
    ui.data_mut(|d| d.insert_temp(id, text));
    None
}

/// Draws tab `index`'s PDF in place of its editor.
pub fn show(app: &mut App, ui: &mut Ui, index: usize) {
    edit::receive(app, ui.ctx());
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
    let mut bar = Bar::new(ui, "pdf", full.min, full.width(), 30.0, 3.0);
    let header = bar.rect;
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
    let opening = app.pdfs.opening.contains_key(&tab_id);
    if opening {
        // (looked for again)
        ctx.request_repaint_after(std::time::Duration::from_millis(50));
    }
    let view = app.pdfs.views.get_mut(&tab_id);
    let Some(v) = view.filter(|v| v.closed.is_none()) else {
        painter.text(
            area.center(),
            egui::Align2::CENTER_CENTER,
            "Opening the PDF…",
            egui::FontId::proportional(14.0),
            t.dim_text,
        );
        return;
    };
    v.side = ctx.input(|i| i.max_texture_side).clamp(256, MAX_SIDE) as u32;
    if v.paper != app.pdfs.paper {
        v.paper = app.pdfs.paper;
        v.stale();
        v.thumbs.changed(None);
    }
    if v.spread != app.pdfs.spread {
        v.spread = app.pdfs.spread;
        v.scroll_to.get_or_insert(Target::Page(v.current));
    }
    receive(v, &ctx, tab_id);
    let tools = (v.edit.on && v.doc.is_ok()).then(|| {
        let min = pos2(full.left(), header.bottom() + 1.0);
        Bar::new(ui, "pdf_tools", min, full.width(), TOOLS, 3.0)
    });
    if let Some(tools) = &tools {
        area.min.y += tools.rect.height();
    }
    let mut did = review::Did::default();
    let sidebar = Pdfs::side_open(app.pdfs.sidebar, v);
    let mut side_at = None;
    if sidebar && area.width() > 2.0 * side::MIN {
        let (left, rest) = side::place(ui, &mut app.pdfs.side_width, area, tab_id);
        side_at = Some(left);
        area = rest;
    }

    let (mut widest, tallest) = match &v.doc {
        Ok(d) => d
            .sizes
            .iter()
            .fold((0f32, 0f32), |(a, b), (w, h)| (a.max(*w), b.max(*h))),
        Err(_) => (1.0, 1.0),
    };
    if v.spread != Spread::One {
        widest *= 2.0;
    }
    let zoom = resolve_zoom(v.zoom, widest, tallest, area.size());
    let old_zoom = v.resolved;
    v.resolved = zoom;
    let n = v.page_count();

    // the search goes on through the pages, and the list of comments
    if v.search_step() || (sidebar && v.scan_step()) {
        ctx.request_repaint();
    }
    let mut asked = None;
    // the panel (a click takes effect in this frame)
    if let Some(rect) = side_at {
        match side::show(ui, v, &mut app.pdfs.side, rect, &t, tab_id) {
            Some(Picked::Goal(g)) => did.goal = Some(g),
            Some(Picked::Note(page, id)) => v.show_note(page, id),
            Some(Picked::Page(page)) => v.go_to_page(page),
            Some(Picked::Pages(action)) => asked = Some(edit::Asked::Pages(action)),
            None => {}
        }
    }

    // the header
    {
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
        bar.left(ui, |ui| {
            match about {
                Some((info, title)) => {
                    if ui
                        .selectable_label(sidebar, "Contents")
                        .on_hover_text("Table of contents, list of comments and page thumbnails")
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
                            // (the field is drawn already)
                            ctx.request_repaint();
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
                    if full.width() > 1280.0 {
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
        });
        bar.right(ui, |ui| {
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
                    crate::native_lang::ui("No matches").into_owned()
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
            let view = ui.menu_button("View", |ui| {
                let (spread, paper) = (app.pdfs.spread, app.pdfs.paper);
                for (on, label, id) in [
                    (spread == Spread::One, "One Page", CMD_PDF_ONE_PAGE),
                    (spread == Spread::Two, "Two Pages", CMD_PDF_TWO_PAGES),
                    (
                        spread == Spread::Cover,
                        "Two Pages with Cover",
                        CMD_PDF_COVER,
                    ),
                    (
                        paper == Paper::Original,
                        "Original Colours",
                        CMD_PDF_PAPER_ORIGINAL,
                    ),
                    (paper == Paper::Sepia, "Sepia Pages", CMD_PDF_PAPER_SEPIA),
                    (paper == Paper::Dark, "Dark Pages", CMD_PDF_PAPER_DARK),
                ] {
                    if id == CMD_PDF_PAPER_ORIGINAL {
                        ui.separator();
                    }
                    if ui.radio(on, label).clicked() {
                        command = Some(id);
                        ui.close();
                    }
                }
            });
            view.response
                .on_hover_text("How the pages lie, and their colours");
            // the zoom
            let zl = |z: Zoom| match z {
                Zoom::Auto => crate::native_lang::ui("Automatic").into_owned(),
                Zoom::Width => crate::native_lang::ui("Fit Width").into_owned(),
                Zoom::Page => crate::native_lang::ui("Fit Page").into_owned(),
                Zoom::Scale(s) => format!("{:.0}%", s * 100.0),
            };
            if ui
                .small_button("+")
                .on_hover_text(crate::shortcuts::shown("Zoom In (Ctrl+Plus)"))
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
                    for s in [0.5, 0.75, 1.0, 1.25, 1.5, 2.0, 3.0, 4.0, 8.0, 16.0] {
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
                .on_hover_text(crate::shortcuts::shown("Zoom Out (Ctrl+Minus)"))
                .clicked()
            {
                command = Some(CMD_PDF_ZOOM_OUT);
            }
        });
        bar.done(ui);
    }

    if let Some(tools) = tools {
        let row = tools.rect;
        painter.rect_filled(row, 0.0, t.bg);
        painter.hline(row.x_range(), row.bottom(), Stroke::new(1.0, t.line));
        let ink = &mut app.pdfs.ink;
        if let Some(a) = wrap_bar::single(tools, ui, |ui| edit::bar(ui, v, ink, &mut did)) {
            asked = Some(a);
        }
    }

    let doc_sizes = match &v.doc {
        Err(e) if e == reader::LOCKED => {
            if let Some(p) =
                ask_password(ui, area, tab_id, app.pdfs.passwords.contains_key(&tab_id))
            {
                app.pdfs.passwords.insert(tab_id, p);
                app.pdfs.views.remove(&tab_id);
                ctx.request_repaint();
            }
            return;
        }
        Err(e) => {
            painter.text(
                area.center(),
                egui::Align2::CENTER_CENTER,
                format!("This PDF file could not be shown: {e}"),
                egui::FontId::proportional(14.0),
                t.dim_text,
            );
            if !opening && crate::apart::offer(ui, area) {
                app.pdfs.views.clear();
                ctx.request_repaint();
            }
            return;
        }
        Ok(d) => d.sizes.clone(),
    };
    let (places, content) = layout(&doc_sizes, zoom, v.spread);

    // where to scroll: where it was asked, or kept in place when the zoom
    // changed
    let mut offset = None;
    let zoom_at = v.zoom_at.take();
    if let Some(to) = v.scroll_to.take() {
        let place = |p: usize, y: f32, above: f32| {
            let top = places.get(p).map_or(0.0, |p| p.y);
            // (the middle of the pages, when they get another size)
            let x = match (old_zoom - zoom).abs() > 1e-4 {
                true => ((content.x - area.width()) / 2.0).max(0.0),
                false => v.scroll.x,
            };
            vec2(x, (top + y * POINTS * zoom - above).max(0.0))
        };
        offset = Some(match to {
            Target::Page(p) => place(p, 0.0, GAP),
            Target::Place(p, y) => place(p, y, GAP),
            Target::Match(p, at) => {
                let mut to = place(p, at.top(), area.height() / 3.0);
                let left = content.x.max(area.width()) / 2.0
                    + places.get(p).map_or(0.0, |p| p.x)
                    + at.left() * POINTS * zoom;
                let right = left + at.width() * POINTS * zoom;
                if left < to.x || right > to.x + area.width() {
                    to.x = ((left + right - area.width()) / 2.0).clamp(0.0, left);
                }
                to
            }
        });
    } else if (old_zoom - zoom).abs() > 1e-4 && old_zoom > 0.0 {
        let still = zoom_at.unwrap_or(area.size() / 2.0);
        let old = layout(&doc_sizes, old_zoom, v.spread);
        let new = (&places[..], content);
        let old = (&old.0[..], old.1);
        offset = Some(kept(
            v.scroll,
            still,
            area.size(),
            old,
            new,
            zoom / old_zoom,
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
    // (not at every step of a zoom that goes on)
    let still = (old_zoom - zoom).abs() < 1e-4 || old_zoom == 0.0;
    if !still {
        ctx.request_repaint();
    }
    let paper = {
        let [r, g, b] = v.paper.colour();
        Color32::from_rgb(r, g, b)
    };
    let mut drag_to: Option<Spot> = None;
    let mut drag_from: Option<Spot> = None;
    let mut clicked_off = false;
    let mut word_at: Option<Spot> = None;
    let mut page_id = None;
    let mut body = None;
    let mut crop_id = None;
    cut::check(v);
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
            let top = places[i].y;
            if top > viewport.bottom() + 400.0 || top + size.y < viewport.top() - 400.0 {
                continue;
            }
            // on whole pixels, and as many of them as its picture has
            let at = origin + vec2(width / 2.0 + places[i].x, top);
            let snap = |v: f32| (v * pixels_per_point).round() / pixels_per_point;
            let page_rect = Rect::from_min_size(
                pos2(snap(at.x), snap(at.y)),
                vec2(snap(size.x), snap(size.y)),
            );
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
            painter.rect_filled(page_rect, 0.0, paper);
            let all = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
            match (v.pages.get(&i), v.thumbs.picture(i)) {
                (Some(r), _) => {
                    painter.image(r.texture.id(), page_rect, all, Color32::WHITE);
                    if let Some(d) = v.details.get(&i) {
                        let k = [0, 1].map(|n| page_rect.size()[n] / d.want.size[n] as f32);
                        let [x, y, w, h] = d.want.part.map(|n| n as f32);
                        let at = page_rect.min + vec2(x * k[0], y * k[1]);
                        let part = Rect::from_min_size(at, vec2(w * k[0], h * k[1]));
                        painter.image(d.texture.id(), part, all, Color32::WHITE);
                    }
                }
                // the small one until then
                (None, Some(small)) => {
                    painter.image(small, page_rect, all, Color32::WHITE);
                }
                (None, None) => {
                    let text = match v.unreadable.contains(&i) {
                        true => format!("Page {} could not be drawn", i + 1),
                        false => crate::said!("Page {}", i + 1),
                    };
                    painter.text(
                        page_rect.center(),
                        egui::Align2::CENTER_CENTER,
                        text,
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
            if v.current != best.0 {
                // the number in the bar is drawn before the pages
                ctx.request_repaint();
            }
            v.current = best.0;
        }
        // draw the pages in view at the zoom, nearest first
        visible.sort_by_key(|(i, _)| (*i as i64 - v.current as i64).abs());
        let doc = v.doc.as_ref().ok().cloned();
        let size_of = |i: usize| doc.as_ref().map_or([1; 2], |d| d.pixels(i, wanted_scale));
        let window = viewport.translate(origin.to_vec2());
        let mut waits = false;
        for (i, page_rect) in &visible {
            let i = *i;
            if !page_rect.intersects(window) || v.unreadable.contains(&i) {
                continue;
            }
            let seen = page_rect.intersect(window);
            let size = size_of(i);
            let at = |v: f32, from: f32, long: f32, most: u32| {
                ((v - from) / long.max(1e-3) * most as f32).clamp(0.0, most as f32)
            };
            let x = |v: f32| at(v, page_rect.left(), page_rect.width(), size[0]);
            let y = |v: f32| at(v, page_rect.top(), page_rect.height(), size[1]);
            let seen = [
                x(seen.left()).floor() as u32,
                y(seen.top()).floor() as u32,
                x(seen.right()).ceil() as u32,
                y(seen.bottom()).ceil() as u32,
            ];
            if let Some(want) = missing(v, i, size, seen) {
                waits = true;
                if still && !v.pending.iter().any(|p| p.page == i) {
                    request(v, &ctx, tab_id, want);
                }
            }
            if in_one(size, v.side) {
                v.details.remove(&i);
            }
        }
        // then the next one and the one before, to be there at once
        if !waits && still && !crate::platform::IS_WEB && v.pending.is_empty() {
            let (first, last) = visible
                .iter()
                .fold((v.current, v.current), |(a, b), (i, _)| {
                    (a.min(*i), b.max(*i))
                });
            let ahead = [last + 1, first.saturating_sub(1)];
            let near = visible.iter().map(|(i, _)| *i).chain(ahead);
            let next = near
                .filter(|i| *i < doc_sizes.len() && !v.unreadable.contains(i))
                .filter(|i| i.abs_diff(v.current) <= 2)
                .find_map(|i| {
                    let old = v.pages.get(&i).is_none_or(|r| r.scale == 0.0);
                    old.then(|| missing(v, i, size_of(i), [0; 4])).flatten()
                });
            if let Some(want) = next {
                request(v, &ctx, tab_id, want);
            }
        }
        // forget the pictures of pages far away
        let near: HashSet<usize> = visible.iter().map(|(i, _)| *i).collect();
        v.pages
            .retain(|i, _| near.contains(i) || i.abs_diff(v.current) <= 2);
        v.details.retain(|i, _| near.contains(i));

        // links, comments and fields lie over the page: a click is theirs,
        // dragging selects the text below
        for (i, page_rect) in &visible {
            if page_rect.intersects(ui.clip_rect()) {
                // (what was cropped off the page is not shown beside it)
                let clip = ui.clip_rect();
                ui.set_clip_rect(clip.intersect(*page_rect));
                review::overlay(ui, v, *i, *page_rect, zoom, &mut did);
                ui.set_clip_rect(clip);
                if v.tool == Tool::Crop {
                    let body = cut::overlay(ui, v, *i, *page_rect);
                    if body.has_focus() {
                        crop_id = Some(body.id);
                    }
                } else if v.edit.on {
                    edit::overlay(ui, v, *i, *page_rect, zoom, &app.pdfs.ink, &mut did);
                }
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
        body = Some(resp.clone());
        // the pages take the keyboard from the search field when clicked
        if resp.drag_started() || resp.clicked() {
            resp.request_focus();
            v.edit.chosen = None;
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
                Tool::Change => egui::CursorIcon::Default,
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
            let label = if v.edit.on {
                "Stop Editing"
            } else {
                "Edit Page"
            };
            if ui.button(label).clicked() {
                command = Some(CMD_PDF_EDIT);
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
    // the small pictures come after the pages
    if let (true, Ok(doc)) = (v.pending.is_empty(), &v.doc) {
        v.thumbs.draw(&ctx, doc, v.paper);
    }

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

    let keys_free = ctx.memory(|m| {
        m.focused()
            .is_none_or(|f| Some(f) == page_id || Some(f) == crop_id)
    });
    let cursor = app.pdfs.cursor;
    if let Some(body) = &body {
        let reads = keys_free && v.tool != Tool::Crop && !v.edit.on;
        let shown = spoken::Shown {
            path: app.tabs[index].kind_path(),
            pages: &pages_at,
            area,
            scale: POINTS * zoom,
            keys: focused && command.is_none() && reads,
            cursor,
            color: t.text,
        };
        spoken::show(ui, v, body, &shown);
    }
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
            edit::keys(i, v, &mut did);
            if let Some(a) = cut::keys(i, v) {
                asked = Some(edit::Asked::Crop(a));
            }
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
            v.zoom = Zoom::Scale((zoom * pinch).clamp(0.1, MOST));
            v.zoom_at = ctx.pointer_latest_pos().map(|p| p - area.min);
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
    match asked {
        Some(edit::Asked::Pages(action)) => edit::act(app, &ctx, index, action),
        Some(edit::Asked::Picture) => edit::pick_picture(app, &ctx, index),
        Some(edit::Asked::Copy) => edit::save_as(app, &ctx, index, None),
        Some(edit::Asked::Crop(a)) => cut::act(app, &ctx, index, a),
        Some(edit::Asked::Close) => command = Some(CMD_PDF_EDIT),
        None => {}
    }
    if let Some(id) = command {
        if index != app.active {
            app.activate(index);
        }
        app.pending_commands.push(id);
    }
}
