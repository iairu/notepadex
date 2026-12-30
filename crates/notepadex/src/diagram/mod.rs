//! Beyond Notepad++: Excalidraw drawings (`.excalidraw`) and draw.io
//! diagrams (`.drawio`), shown and edited in their tab. The files are the
//! ones those programs read and write. All of it is Rust: the crate
//! `nex-diagram` reads, changes and draws the files, and this module is
//! the editor around it, the same for both.
//!
//! - The toolbar holds the tools, with Excalidraw's keys: V selects, R is a
//!   rectangle, A an arrow, T text and so on. Q keeps a tool chosen.
//! - Drag a shape to move it, its corners to resize it, the round handle
//!   above it to turn it. Arrows stay on the shapes they were dropped on.
//! - Double-click a shape (or press Enter) to type in it.
//! - The panel on the right has the properties of what is selected, or of
//!   the next shape. draw.io diagrams have their shapes on the left and
//!   their pages at the bottom.
//! - The wheel moves around, Ctrl+wheel zooms, the space bar held drags.
//!
//! Every change is written back into the document, only where it differs,
//! so saving, undo and the dirty marker work as for any
//! file. "Open as Text" shows the JSON or XML.

mod draw;
pub use draw::filled;
mod fonts;
pub use fonts::add_to as add_fonts;
mod panels;
mod shelf;
mod view;

use crate::app::App;
use draw::{At, Cache, Look};
use nex_diagram::drawio::{self, File};
use nex_diagram::excalidraw::{self, Scene};
use nex_diagram::geom::{p, Color, P, R};
use nex_diagram::model::{self, frame as frame_of, Fonts, Id, Kind, Model, Order, Prop};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
pub use view::show;

pub const CMD_NEW_EXCALIDRAW: i32 = 913_600;
pub const CMD_NEW_DRAWIO: i32 = 913_601;
const CMD_AS_TEXT: i32 = 913_602;
const CMD_DELETE: i32 = 913_603;
const CMD_SELECT_ALL: i32 = 913_604;
const CMD_COPY: i32 = 913_605;
const CMD_CUT: i32 = 913_606;
const CMD_DUPLICATE: i32 = 913_607;
const CMD_ZOOM_IN: i32 = 913_608;
const CMD_ZOOM_OUT: i32 = 913_609;
const CMD_ZOOM_FIT: i32 = 913_610;
const CMD_ZOOM_RESET: i32 = 913_611;
const CMD_GROUP: i32 = 913_612;
const CMD_UNGROUP: i32 = 913_613;
const CMD_FIND: i32 = 913_614;
const CMD_FIND_NEXT: i32 = 913_615;
const CMD_FIND_PREVIOUS: i32 = 913_616;
const CMD_FRONT: i32 = 913_617;
const CMD_BACK: i32 = 913_618;
const CMD_FORWARD: i32 = 913_619;
const CMD_BACKWARD: i32 = 913_620;
const CMD_LOCK: i32 = 913_621;
const CMD_UNLOCK_ALL: i32 = 913_622;
const CMD_COPY_IMAGE: i32 = 913_623;
const CMD_PANELS: i32 = 913_624;
const CMD_LIGHT: i32 = 913_625;
const CMD_PICTURE: i32 = 913_626;
const CMD_LIBRARY: i32 = 913_627;
const CMD_TO_LIBRARY: i32 = 913_628;
const CMD_COPY_SVG: i32 = 913_629;
const CMD_SVG: i32 = 913_630;
const CMD_PNG: i32 = 913_631;
const CMD_PDF: i32 = 913_632;
/// The first of [`LINES`], the others after it.
const CMD_LINE_UP: i32 = 913_640;
/// Takes a menu shortcut away from the document while a field has the
/// keyboard (the field has the key).
const CMD_NOTHING: i32 = 913_649;

pub const NEW_EXCALIDRAW: &str = "New Excalidraw Drawing";
pub const NEW_DRAWIO: &str = "New draw.io Diagram";

/// How selected shapes are lined up.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum LineUp {
    Left,
    Center,
    Right,
    Top,
    Middle,
    Bottom,
    Across,
    Down,
}

const LINES: [(&str, LineUp); 8] = [
    ("Align Left", LineUp::Left),
    ("Align Centre", LineUp::Center),
    ("Align Right", LineUp::Right),
    ("Align Top", LineUp::Top),
    ("Align Middle", LineUp::Middle),
    ("Align Bottom", LineUp::Bottom),
    ("Distribute Horizontally", LineUp::Across),
    ("Distribute Vertically", LineUp::Down),
];

pub fn handles(id: i32) -> bool {
    (CMD_NEW_EXCALIDRAW..=CMD_NOTHING).contains(&id)
}

pub fn palette_entries() -> impl Iterator<Item = (String, i32)> {
    let lines = LINES
        .iter()
        .enumerate()
        .map(|(i, (name, _))| (format!("Diagram: {name}"), CMD_LINE_UP + i as i32));
    [
        ("File: New Excalidraw Drawing", CMD_NEW_EXCALIDRAW),
        ("File: New draw.io Diagram", CMD_NEW_DRAWIO),
        ("Diagram: Show as Text / as Diagram", CMD_AS_TEXT),
        ("Diagram: Group", CMD_GROUP),
        ("Diagram: Ungroup", CMD_UNGROUP),
        ("Diagram: Bring to Front", CMD_FRONT),
        ("Diagram: Send to Back", CMD_BACK),
        ("Diagram: Bring Forward", CMD_FORWARD),
        ("Diagram: Send Backward", CMD_BACKWARD),
        ("Diagram: Lock Selection", CMD_LOCK),
        ("Diagram: Unlock Everything", CMD_UNLOCK_ALL),
        ("Diagram: Insert Picture...", CMD_PICTURE),
        ("Diagram: Find in Diagram", CMD_FIND),
        ("Diagram: Open Shape Library...", CMD_LIBRARY),
        ("Diagram: Add Selection to My Library", CMD_TO_LIBRARY),
        ("Diagram: Copy as Picture", CMD_COPY_IMAGE),
        ("Diagram: Copy as SVG", CMD_COPY_SVG),
        ("Diagram: Export as SVG", CMD_SVG),
        ("Diagram: Export as PNG", CMD_PNG),
        ("Diagram: Export as PDF", CMD_PDF),
        ("Diagram: Show / Hide Panels", CMD_PANELS),
        ("Diagram: Original Colours On / Off", CMD_LIGHT),
        ("Diagram: Zoom to Fit", CMD_ZOOM_FIT),
        ("Diagram: Actual Size", CMD_ZOOM_RESET),
    ]
    .into_iter()
    .map(|(t, id)| (t.to_string(), id))
    .chain(lines)
}

/// A file of either format.
enum Doc {
    Scene(Box<Scene>),
    File(Box<File>),
}

impl Doc {
    fn parse(text: &str, drawio: bool, fonts: Fonts) -> Result<Doc, String> {
        Ok(if drawio {
            Doc::File(Box::new(File::parse(text, fonts)?))
        } else {
            Doc::Scene(Box::new(Scene::parse(text, fonts)?))
        })
    }

    fn get(&self) -> &dyn Model {
        match self {
            Doc::Scene(s) => &**s,
            Doc::File(f) => &**f,
        }
    }

    fn edit(&mut self) -> &mut dyn Model {
        match self {
            Doc::Scene(s) => &mut **s,
            Doc::File(f) => &mut **f,
        }
    }

    /// What was chosen for the next shape, and the page, are not in the
    /// file: they come from the same file as it was before.
    fn goes_on_from(&mut self, old: &Doc) {
        match (self, old) {
            (Doc::Scene(new), Doc::Scene(old)) => new.set_next(old.next().clone()),
            (Doc::File(new), Doc::File(old)) => new.goes_on_from(old),
            _ => {}
        }
    }
}

/// The diagrams of the open tabs, and what they share.
#[derive(Default)]
pub struct Boards {
    /// Tabs shown as text (by tab id).
    pub as_text: HashSet<u64>,
    /// Tabs shown as a diagram though their name does not say so, and
    /// whether as draw.io's.
    pub forced: HashMap<u64, bool>,
    views: HashMap<u64, View>,
    side: panels::Side,
    /// Brings the pictures diagrams link to.
    loader: crate::md_images::Loader,
    /// How many tabs there were in the last frame.
    tabs: usize,
    fonts: Option<(Fonts, bool)>,
    /// A diagram was opened: egui gets the handwriting font.
    pub hand: bool,
    /// It has it.
    pub hand_added: bool,
}

impl Boards {
    /// The fonts text is measured with, and whether they are the found
    /// ones; made when the first diagram opens.
    fn fonts(&mut self, faces: Option<&crate::umlet::paint::Faces>) -> (Fonts, bool) {
        if let Some(f) = self.fonts.as_ref().filter(|f| f.1 == faces.is_some()) {
            return f.clone();
        }
        let f = (
            Arc::new(fonts::Widths::new(faces)) as Fonts,
            faces.is_some(),
        );
        self.fonts = Some(f.clone());
        f
    }
}

#[derive(Clone, Debug, PartialEq)]
enum Tool {
    Hand,
    Select,
    /// A shape by its name, or its draw.io style.
    Shape(String),
    Line(String),
    Pen,
    Text,
    Eraser,
}

/// A side or corner of the frame that is dragged.
type Edge = (i8, i8);

enum Drag {
    Pan,
    Move {
        ids: Vec<Id>,
        from: P,
        /// How far it is moved so far.
        by: P,
        frame: R,
    },
    Resize {
        edge: Edge,
        /// As they were.
        ids: Vec<model::Shape>,
        frame: R,
        /// One shape turned by this is resized along its own sides.
        angle: f64,
        from: P,
    },
    Turn {
        ids: Vec<model::Shape>,
        center: P,
        from: f64,
    },
    /// Point `k` of a line.
    Point {
        id: Id,
        k: usize,
        points: Vec<P>,
        over: Option<Id>,
    },
    /// A part of a line between corners, across.
    Part {
        id: Id,
        part: model::Part,
        /// It goes across the page, and moves up and down.
        level: bool,
        moved: bool,
    },
    /// A shape being drawn.
    Shape {
        id: Id,
        from: P,
    },
    /// A connector being drawn, and what it began at.
    Line {
        id: Id,
        from: P,
        start: Option<Id>,
        over: Option<Id>,
    },
    Pen {
        points: Vec<P>,
        pressures: Vec<f64>,
    },
    Lasso {
        from: P,
        to: P,
        keep: Vec<Id>,
    },
    Erase {
        ids: Vec<Id>,
        last: P,
    },
}

/// A line made click by click.
struct Clicks {
    id: Id,
    points: Vec<P>,
    start: Option<Id>,
}

/// Text being typed in the diagram.
struct Typing {
    id: Id,
    text: String,
    /// It is new: nothing typed means it goes away.
    new: bool,
    focused: bool,
    style: nex_diagram::geom::Text,
}

#[derive(Default)]
struct Find {
    text: String,
    focused: bool,
}

struct View {
    /// The document revision the diagram was read from.
    revision: u64,
    drawio: bool,
    doc: Result<Doc, String>,
    /// It was measured with the found fonts.
    fonts: bool,
    cache: Cache,
    /// Where the diagram's origin is, from the top left of its area.
    pan: egui::Vec2,
    zoom: f32,
    /// Fit the diagram to the tab on the next frame.
    fit: bool,
    selected: Vec<Id>,
    /// The properties of what is selected, until something changes.
    props: Option<Vec<Prop>>,
    tool: Tool,
    /// The tool stays after it was used.
    keep: bool,
    drag: Option<Drag>,
    clicks: Option<Clicks>,
    typing: Option<Typing>,
    /// Lines the moved shapes snap to.
    guides: Vec<(P, P)>,
    /// The diagram's area last frame.
    area: egui::Rect,
    /// Where the pointer was last over the diagram.
    pointer: Option<P>,
    find: Option<Find>,
    /// The model changed, and the document does not have it yet.
    pending: bool,
    /// The name of a page being typed.
    naming: Option<(usize, String)>,
    /// The name of a layer being typed.
    naming_layer: Option<(usize, String)>,
    /// Addresses of pictures on their way.
    awaited: Vec<String>,
}

impl View {
    fn new(drawio: bool) -> View {
        View {
            revision: u64::MAX,
            drawio,
            doc: Err(String::new()),
            fonts: false,
            cache: Cache::default(),
            pan: egui::Vec2::ZERO,
            zoom: 1.0,
            fit: true,
            selected: Vec::new(),
            props: None,
            tool: Tool::Select,
            keep: false,
            drag: None,
            clicks: None,
            typing: None,
            guides: Vec::new(),
            area: egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0)),
            pointer: None,
            find: None,
            pending: false,
            naming: None,
            naming_layer: None,
            awaited: Vec::new(),
        }
    }

    fn at(&self) -> At {
        At {
            origin: self.area.min + self.pan,
            zoom: self.zoom,
        }
    }

    fn model(&self) -> Option<&dyn Model> {
        self.doc.as_ref().ok().map(Doc::get)
    }

    /// The diagram, to change it.
    fn edit(&mut self) -> Option<&mut dyn Model> {
        self.props = None;
        self.pending = true;
        self.doc.as_mut().ok().map(Doc::edit)
    }

    /// Selects `ids`, those that are there.
    fn select(&mut self, mut ids: Vec<Id>) {
        if let Some(m) = self.model() {
            ids.retain(|id| m.index(id).is_some());
        }
        let mut seen = HashSet::new();
        ids.retain(|id| seen.insert(id.clone()));
        self.selected = ids;
        self.props = None;
    }

    /// The box around what is selected.
    fn frame(&self) -> Option<R> {
        let m = self.model()?;
        frame_of(self.selected.iter().filter_map(|id| m.shape(id)))
    }

    fn zoom_about(&mut self, new: f32, screen: egui::Pos2) {
        let new = new.clamp(0.02, 30.0);
        let k = new / self.zoom;
        self.pan = (screen - self.area.min) - ((screen - self.area.min) - self.pan) * k;
        self.zoom = new;
    }

    fn fit_now(&mut self) {
        self.fit = false;
        let b = self.model().and_then(|m| model::bounds(m.shapes()));
        let Some(b) = b else {
            self.zoom = 1.0;
            self.pan = self.area.size() / 2.0;
            return;
        };
        self.show_box(b, 1.0);
    }

    /// Moves and zooms so that `b` fills the area, no larger than `most`.
    fn show_box(&mut self, b: R, most: f32) {
        let room = (self.area.size() - egui::vec2(60.0, 60.0)).max(egui::vec2(50.0, 50.0));
        self.zoom = (room.x / b.w.max(1.0) as f32)
            .min(room.y / b.h.max(1.0) as f32)
            .clamp(0.02, most);
        let c = b.center();
        self.pan = self.area.size() / 2.0 - egui::vec2(c.x as f32, c.y as f32) * self.zoom;
    }

    /// Moves the diagram until `b` shows.
    fn reveal(&mut self, b: &R) {
        let s = self.at().rect(b);
        if !self.area.shrink(10.0).contains_rect(s) {
            self.pan += self.area.center() - s.center();
        }
    }

    /// Selects the next (or previous) shape whose text has the word.
    fn find_next(&mut self, forward: bool) -> Option<bool> {
        let needle = self.find.as_ref()?.text.to_lowercase();
        let found = self.found(&needle);
        if found.is_empty() {
            return Some(false);
        }
        let n = found.len();
        let now = match &self.selected[..] {
            [one] => found.iter().position(|i| i == one),
            _ => None,
        };
        let next = found[match (now, forward) {
            (Some(k), true) => (k + 1) % n,
            (Some(k), false) => (k + n - 1) % n,
            (None, true) => 0,
            (None, false) => n - 1,
        }]
        .clone();
        let b = self.model()?.shape(&next)?.frame();
        self.select(vec![next]);
        self.reveal(&b);
        Some(true)
    }

    /// The shapes with `needle` (in small letters) in their text.
    fn found(&self, needle: &str) -> Vec<Id> {
        let Some(m) = self.model().filter(|_| !needle.is_empty()) else {
            return Vec::new();
        };
        let mut found: Vec<Id> = Vec::new();
        for s in m.shapes() {
            if m.words(&s.id).to_lowercase().contains(needle) {
                let id = m.owner(&s.id);
                if !found.contains(&id) {
                    found.push(id);
                }
            }
        }
        found
    }

    /// Everything a click could select.
    fn everything(&self) -> Vec<Id> {
        self.model().map_or(Vec::new(), |m| {
            m.shapes()
                .iter()
                .filter(|s| !s.locked && m.owner(&s.id) == s.id)
                .map(|s| s.id.clone())
                .collect()
        })
    }
}

/// What a file is by its name: `Some(true)` for draw.io, `Some(false)` for
/// Excalidraw.
pub fn kind_of(name: &str) -> Option<bool> {
    let name = name.to_ascii_lowercase();
    let is = |ends: &[&str]| ends.iter().any(|e| name.ends_with(e));
    if is(&[".drawio", ".dio", ".drawio.xml"]) {
        Some(true)
    } else if is(&[".excalidraw", ".excalidraw.json"]) {
        Some(false)
    } else {
        None
    }
}

/// Which kind of diagram tab `index` is.
fn kind(app: &App, index: usize) -> Option<bool> {
    let tab = &app.tabs[index];
    if let Some(k) = app.diagram.forced.get(&tab.id) {
        return Some(*k);
    }
    match &tab.doc.path {
        Some(p) => kind_of(p.file_name()?.to_str()?),
        None => kind_of(&tab.untitled),
    }
}

/// Whether tab `index` is a draw.io diagram; None when it is no diagram.
pub fn is_drawio(app: &App, index: usize) -> Option<bool> {
    kind(app, index)
}

/// The same for Convert, and the page on view.
pub fn kind_and_page(app: &App, index: usize) -> Option<(nex_redraw::Format, usize)> {
    let page = |v: &View| match &v.doc {
        Ok(Doc::File(f)) => f.page(),
        _ => 0,
    };
    Some(if kind(app, index)? {
        let view = app.diagram.views.get(&app.tabs[index].id);
        (nex_redraw::Format::Drawio, view.map_or(0, page))
    } else {
        (nex_redraw::Format::Excalidraw, 0)
    })
}

/// What text in diagrams is measured with.
pub fn measure(app: &mut App) -> Fonts {
    app.diagram.fonts(app.umlet.faces.as_ref()).0
}

/// Whether tab `index` shows its diagram rather than its text.
pub fn shows(app: &App, index: usize) -> bool {
    kind(app, index).is_some() && !app.diagram.as_text.contains(&app.tabs[index].id)
}

fn active_index(app: &App) -> Option<usize> {
    (!app.tabs.is_empty())
        .then(|| crate::views::document_index(app, app.active.min(app.tabs.len() - 1)))
}

/// How tab `index` shows its diagram, for a screen reader.
pub fn surface(app: &App, index: usize) -> Option<crate::a11y_board::Surface> {
    let view = app.diagram.views.get(&app.tabs[index].id)?;
    Some(crate::a11y_board::Surface {
        area: view.area,
        origin: view.at().origin,
        zoom: view.zoom,
        chosen: view
            .selected
            .iter()
            .map(|i| (i.to_string(), None))
            .collect(),
    })
}

/// Selects the first of `ids` that there is, and moves the diagram by `by`.
pub fn choose(app: &mut App, index: usize, ids: &[String], by: egui::Vec2) {
    let Some(view) = app.diagram.views.get_mut(&app.tabs[index].id) else {
        return;
    };
    let known = |m: &dyn Model| {
        let mut ids = ids.iter().map(|id| Id::from(id.as_str()));
        ids.find(|id| m.index(id).is_some())
    };
    let found = view.model().and_then(known);
    view.select(found.into_iter().collect());
    view.pan += by;
}

/// Whether the active tab shows a diagram.
pub fn active(app: &App) -> bool {
    active_index(app).is_some_and(|i| shows(app, i))
}

/// Where a point of the active tab's diagram is on the screen.
#[cfg(test)]
pub fn place(app: &App) -> impl Fn(P) -> egui::Pos2 {
    let i = active_index(app).expect("a tab");
    let at = app.diagram.views[&app.tabs[i].id].at();
    move |q| at.pos(q)
}

/// How many diagrams were read.
#[cfg(test)]
pub fn read_so_far(app: &App) -> usize {
    app.diagram.views.len()
}

/// The active tab's diagram as an SVG drawing, for printing.
pub fn drawing(app: &App) -> Option<String> {
    let i = active_index(app).filter(|i| shows(app, *i))?;
    let view = app.diagram.views.get(&app.tabs[i].id)?;
    let fonts = &app.diagram.fonts.as_ref()?.0;
    picture(view.model()?, fonts, &[]).ok()
}

/// The menu commands that act on the diagram instead of the text while a
/// diagram shows.
pub fn translate(app: &App, ctx: &egui::Context, id: i32) -> Option<i32> {
    use crate::resources::cmd::*;
    if !active(app) {
        return None;
    }
    let field = ctx.memory(|m| m.focused().is_some());
    Some(match id {
        IDM_EDIT_COPY | IDM_EDIT_CUT | IDM_EDIT_PASTE | IDM_EDIT_DELETE | IDM_EDIT_SELECTALL
        | IDM_EDIT_DUP_LINE | IDM_EDIT_UNDO | IDM_EDIT_REDO
            if field =>
        {
            CMD_NOTHING
        }
        IDM_EDIT_COPY => CMD_COPY,
        IDM_EDIT_CUT => CMD_CUT,
        IDM_EDIT_DELETE => CMD_DELETE,
        IDM_EDIT_SELECTALL => CMD_SELECT_ALL,
        IDM_EDIT_DUP_LINE => CMD_DUPLICATE,
        IDM_VIEW_ZOOMIN => CMD_ZOOM_IN,
        IDM_VIEW_ZOOMOUT => CMD_ZOOM_OUT,
        IDM_VIEW_ZOOMRESTORE => CMD_ZOOM_RESET,
        IDM_SEARCH_FIND => CMD_FIND,
        IDM_SEARCH_FINDNEXT => CMD_FIND_NEXT,
        IDM_SEARCH_FINDPREV => CMD_FIND_PREVIOUS,
        _ => return None,
    })
}

pub fn checked(app: &App, id: i32) -> bool {
    match id {
        CMD_AS_TEXT => app
            .tabs
            .get(app.active)
            .is_some_and(|t| app.diagram.as_text.contains(&t.id)),
        _ => false,
    }
}

/// Forgets the diagrams of closed tabs.
pub fn frame(app: &mut App, ctx: &egui::Context) {
    #[cfg(target_arch = "wasm32")]
    arrived(app, ctx);
    #[cfg(not(target_arch = "wasm32"))]
    let _ = ctx;
    let b = &mut app.diagram;
    // (nothing at all to do in most frames, however many tabs there are)
    if b.views.is_empty() && b.as_text.is_empty() && b.forced.is_empty()
        || std::mem::replace(&mut b.tabs, app.tabs.len()) == app.tabs.len()
    {
        return;
    }
    let ids: HashSet<u64> = app.tabs.iter().map(|t| t.id).collect();
    b.views.retain(|id, _| ids.contains(id));
    b.as_text.retain(|id| ids.contains(id));
    b.forced.retain(|id, _| ids.contains(id));
}

/// What a file chosen in the browser is for.
#[cfg(target_arch = "wasm32")]
#[derive(Clone, Copy)]
enum Picked {
    Library,
    /// For the diagram of this tab.
    Picture(u64),
}

#[cfg(target_arch = "wasm32")]
thread_local! {
    /// The files that came: what for, the name and the content.
    static PICKED: std::cell::RefCell<Vec<(Picked, String, Vec<u8>)>> =
        const { std::cell::RefCell::new(Vec::new()) };
}

/// Opens the browser's file picker.
#[cfg(target_arch = "wasm32")]
fn pick(ctx: &egui::Context, what: Picked) {
    let ctx = ctx.clone();
    crate::platform::pick_files_for(move |name, data| {
        PICKED.with(|p| p.borrow_mut().push((what, name, data)));
        ctx.request_repaint();
    });
}

/// Takes in the files the browser's file picker gave.
#[cfg(target_arch = "wasm32")]
fn arrived(app: &mut App, ctx: &egui::Context) {
    for (what, name, data) in PICKED.with(|p| std::mem::take(&mut *p.borrow_mut())) {
        let note = match what {
            Picked::Library => {
                let text = String::from_utf8_lossy(&data).into_owned();
                let stem = name.rsplit_once('.').map_or(&*name, |n| n.0);
                Some(app.diagram.side.take_library(stem, &text))
            }
            Picked::Picture(id) => {
                let index = app.tabs.iter().position(|t| t.id == id);
                let Some((index, mut view)) =
                    index.and_then(|i| Some((i, app.diagram.views.remove(&id)?)))
                else {
                    continue;
                };
                let done = add_picture(&mut view, data, None);
                commit(app, ctx, index, &mut view);
                app.diagram.views.insert(id, view);
                done.err().map(|e| format!("{name}: {e}"))
            }
        };
        if let Some(note) = note {
            app.notify(ctx, note);
        }
    }
}

/// File > New: an untitled tab with an empty diagram.
fn new_diagram(app: &mut App, drawio: bool) {
    let (ending, text) = if drawio {
        ("drawio", drawio::EMPTY)
    } else {
        ("excalidraw", excalidraw::EMPTY)
    };
    let name = (1..)
        .map(|n| format!("new {n}.{ending}"))
        .find(|name| {
            !app.tabs
                .iter()
                .any(|t| t.doc.path.is_none() && t.untitled == *name)
        })
        .unwrap_or_default();
    let mut doc = nex_core::Document::new();
    doc.set_text(text);
    doc.mark_clean();
    app.push_tab(doc, name);
}

/// How many bytes [`free`] would give back of tab `id`.
#[cfg(not(target_arch = "wasm32"))]
pub fn weight(app: &App, id: u64) -> usize {
    app.diagram.views.get(&id).map_or(0, |v| v.cache.size())
}

/// About how many bytes the shapes of tab `id` take, which [`free`] keeps:
/// reading a large diagram again would hold up the window. `len` is the
/// length of its text.
#[cfg(not(target_arch = "wasm32"))]
pub fn model_weight(app: &App, id: u64, len: usize) -> usize {
    let view = app.diagram.views.get(&id).filter(|v| v.doc.is_ok());
    // (measured with 1,000 shapes)
    view.map_or(0, |v| len * if v.drawio { 32 } else { 14 })
}

/// Lets go of what the diagram of tab `id`, which is not on screen, is drawn
/// with (crate::sleep): it is made again from the diagram.
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
pub fn free(app: &mut App, id: u64) {
    if let Some(v) = app.diagram.views.get_mut(&id) {
        v.cache = Cache::default();
    }
}

/// Writes what changed into the document, as one undo step.
fn commit(app: &mut App, ctx: &egui::Context, index: usize, view: &mut View) {
    if !std::mem::take(&mut view.pending) {
        return;
    }
    let tab = &mut app.tabs[index];
    if tab.view.read_only {
        // read back what the file says
        view.revision = u64::MAX;
        app.notify(ctx, "The diagram is read-only");
        return;
    }
    let Ok(d) = &mut view.doc else {
        return;
    };
    let new = d
        .edit()
        .write(crate::platform::clock_secs() as f64 * 1000.0);
    replace(&mut tab.doc, &new);
    view.revision = tab.doc.revision();
}

/// Makes `new` the text of the document, touching only what differs.
fn replace(doc: &mut nex_core::Document, new: &str) {
    let old = doc.text();
    let (a, b) = (old.as_bytes(), new.as_bytes());
    let mut from = a.iter().zip(b).take_while(|(x, y)| x == y).count();
    while !old.is_char_boundary(from) || !new.is_char_boundary(from) {
        from -= 1;
    }
    if from == a.len() && from == b.len() {
        return;
    }
    let most = a.len().min(b.len()) - from;
    let mut end = a
        .iter()
        .rev()
        .zip(b.iter().rev())
        .take(most)
        .take_while(|(x, y)| x == y)
        .count();
    while !old.is_char_boundary(a.len() - end) || !new.is_char_boundary(b.len() - end) {
        end -= 1;
    }
    let range = doc.byte_to_pos(from)..doc.byte_to_pos(a.len() - end);
    doc.replace_range(range.start, range.end, &new[from..b.len() - end]);
}

/// Reads the document again when it changed (an undo, an edit as text, a
/// newer file on disk) or the fonts did.
fn sync(app: &mut App, index: usize, view: &mut View) {
    let (fonts, found) = app.diagram.fonts(app.umlet.faces.as_ref());
    let doc = &app.tabs[index].doc;
    let rev = doc.revision();
    if view.revision == rev && (view.fonts == found || view.pending || view.drag.is_some()) {
        return;
    }
    let again = view.revision != rev;
    view.revision = rev;
    view.fonts = found;
    let text = doc.text();
    let empty = text.trim().is_empty();
    let mut new = Doc::parse(
        match (empty, view.drawio) {
            (false, _) => &text,
            (true, true) => drawio::EMPTY,
            (true, false) => excalidraw::EMPTY,
        },
        view.drawio,
        fonts,
    );
    if let (Ok(new), Ok(old)) = (&mut new, &view.doc) {
        new.goes_on_from(old);
    }
    view.doc = new;
    view.props = None;
    view.pending = false;
    if again {
        view.drag = None;
        view.clicks = None;
        view.typing = None;
        view.naming = None;
        view.naming_layer = None;
        view.guides.clear();
    }
    let ids = std::mem::take(&mut view.selected);
    view.select(ids);
}

pub fn run(app: &mut App, ctx: &egui::Context, id: i32) {
    match id {
        CMD_NEW_EXCALIDRAW | CMD_NEW_DRAWIO => return new_diagram(app, id == CMD_NEW_DRAWIO),
        CMD_NOTHING => return,
        CMD_PANELS => return app.diagram.side.toggle(|s| &mut s.hidden),
        CMD_LIGHT => return app.diagram.side.toggle(|s| &mut s.light),
        _ => {}
    }
    let Some(index) = active_index(app) else {
        return;
    };
    let tab_id = app.tabs[index].id;
    let Some(drawio) = kind(app, index) else {
        if id == CMD_AS_TEXT {
            // any other file that is one inside
            let text = app.tabs[index].doc.text();
            let (fonts, _) = app.diagram.fonts(app.umlet.faces.as_ref());
            let drawio = text.trim_start().starts_with('<');
            if !text.trim().is_empty() && Doc::parse(&text, drawio, fonts).is_ok() {
                app.diagram.forced.insert(tab_id, drawio);
                return;
            }
        }
        app.notify(ctx, "The document is not an Excalidraw or draw.io diagram");
        return;
    };
    if id == CMD_AS_TEXT {
        if app.diagram.forced.remove(&tab_id).is_none() && !app.diagram.as_text.remove(&tab_id) {
            app.diagram.as_text.insert(tab_id);
        }
        return;
    }
    if !shows(app, index) {
        return;
    }
    let mut view = app
        .diagram
        .views
        .remove(&tab_id)
        .unwrap_or_else(|| View::new(drawio));
    sync(app, index, &mut view);
    act(app, ctx, index, &mut view, id);
    commit(app, ctx, index, &mut view);
    app.diagram.views.insert(tab_id, view);
}

/// Runs command `id` on the diagram.
fn act(app: &mut App, ctx: &egui::Context, index: usize, view: &mut View, id: i32) {
    let ids = view.selected.clone();
    let can_edit = !app.tabs[index].view.read_only;
    let fonts = app.diagram.fonts(app.umlet.faces.as_ref()).0;
    if let Some((_, how)) = LINES
        .get((id - CMD_LINE_UP).max(0) as usize)
        .filter(|_| id >= CMD_LINE_UP && can_edit)
    {
        line_up(view, *how);
        return;
    }
    let edits = matches!(
        id,
        CMD_DELETE
            | CMD_CUT
            | CMD_DUPLICATE
            | CMD_GROUP
            | CMD_UNGROUP
            | CMD_FRONT
            | CMD_BACK
            | CMD_FORWARD
            | CMD_BACKWARD
            | CMD_LOCK
            | CMD_UNLOCK_ALL
            | CMD_PICTURE
    );
    if edits && !can_edit {
        app.notify(ctx, "The diagram is read-only");
        return;
    }
    match id {
        CMD_DELETE => delete(view),
        CMD_SELECT_ALL => {
            let all = view.everything();
            view.select(all);
        }
        CMD_COPY | CMD_CUT => {
            if let Some(m) = view.model().filter(|_| !ids.is_empty()) {
                ctx.copy_text(m.copy(&ids));
                if id == CMD_CUT {
                    delete(view);
                }
            }
        }
        CMD_DUPLICATE => duplicate(view),
        CMD_ZOOM_IN | CMD_ZOOM_OUT => {
            let z = crate::image_view::zoom_step(view.zoom, id == CMD_ZOOM_IN);
            view.zoom_about(z, view.area.center());
        }
        CMD_ZOOM_RESET => view.zoom_about(1.0, view.area.center()),
        CMD_ZOOM_FIT => view.fit_now(),
        CMD_GROUP => {
            if ids.len() < 2 {
                app.notify(ctx, "Select the shapes to group first (Shift+click)");
            } else if let Some(m) = view.edit() {
                m.group(&ids);
                let all = m.group_of(&ids[0]);
                view.select(all);
            }
        }
        CMD_UNGROUP => {
            let grouped = view.model().is_some_and(|m| m.grouped(&ids));
            if let Some(m) = view.edit().filter(|_| grouped) {
                let all = m.ungroup(&ids);
                view.select(all);
            }
        }
        CMD_FRONT | CMD_BACK | CMD_FORWARD | CMD_BACKWARD => {
            let to = match id {
                CMD_FRONT => Order::Front,
                CMD_BACK => Order::Back,
                CMD_FORWARD => Order::Forward,
                _ => Order::Backward,
            };
            if let Some(m) = view.edit().filter(|_| !ids.is_empty()) {
                m.order(&ids, to);
            }
        }
        CMD_LOCK => {
            if let Some(m) = view.edit().filter(|_| !ids.is_empty()) {
                m.lock(&ids, true);
                view.select(Vec::new());
                app.notify(ctx, "Locked. Right-click the diagram to unlock everything");
            }
        }
        CMD_UNLOCK_ALL => {
            if let Some(m) = view.edit() {
                let locked: Vec<Id> = m
                    .shapes()
                    .iter()
                    .filter(|s| s.locked)
                    .map(|s| s.id.clone())
                    .collect();
                m.lock(&locked, false);
                view.select(locked);
            }
        }
        CMD_FIND => {
            view.find.get_or_insert_default().focused = false;
        }
        CMD_FIND_NEXT | CMD_FIND_PREVIOUS => {
            if view.find.is_none() {
                view.find = Some(Find::default());
            } else if view.find_next(id == CMD_FIND_NEXT) == Some(false) {
                app.notify(ctx, "Not found in the diagram");
            }
        }
        CMD_PICTURE => insert_picture(app, ctx, view),
        CMD_LIBRARY => {
            if let Some(note) = app.diagram.side.open_library(ctx) {
                app.notify(ctx, note);
            }
        }
        CMD_TO_LIBRARY => {
            let note = match view.model() {
                Some(m) if !ids.is_empty() => {
                    let what = m.copy(&ids);
                    let side = &mut app.diagram.side;
                    match side.add_own(view.drawio, what, &fonts) {
                        Ok(()) => crate::said!("Added to {}", shelf::OWN),
                        Err(e) => e,
                    }
                }
                _ => "Select the shapes to add to the library first".to_string(),
            };
            app.notify(ctx, note);
        }
        CMD_COPY_IMAGE | CMD_COPY_SVG | CMD_SVG | CMD_PNG | CMD_PDF => {
            let Some(m) = view.model() else {
                return;
            };
            let part = matches!(id, CMD_COPY_IMAGE | CMD_COPY_SVG);
            let svg = picture(m, &fonts, if part { &ids } else { &[] });
            let done = svg.and_then(|svg| match id {
                CMD_COPY_IMAGE => {
                    ctx.copy_image(pixels(&svg)?);
                    app.notify(ctx, "Copied as a picture");
                    Ok(())
                }
                CMD_COPY_SVG => {
                    ctx.copy_text(svg);
                    app.notify(ctx, "Copied as SVG");
                    Ok(())
                }
                CMD_SVG => {
                    let bytes = svg.as_bytes();
                    crate::umlet::save_bytes(app, ctx, index, bytes, "SVG drawing", "svg");
                    Ok(())
                }
                CMD_PDF => {
                    let bytes = crate::umlet::pdf(&svg, "", None)?;
                    crate::umlet::save_bytes(app, ctx, index, &bytes, "PDF document", "pdf");
                    Ok(())
                }
                _ => {
                    let bytes = png(&pixels(&svg)?)?;
                    crate::umlet::save_bytes(app, ctx, index, &bytes, "PNG picture", "png");
                    Ok(())
                }
            });
            if let Err(e) = done {
                app.notify(ctx, e);
            }
        }
        _ => {}
    }
}

/// The pages of the diagram file `text` as SVG, without the empty ones.
pub fn svgs(text: &str, drawio: bool) -> Result<Vec<String>, String> {
    let fonts: Fonts = std::sync::Arc::new(fonts::Widths::new(None));
    let mut doc = Doc::parse(text, drawio, fonts.clone())?;
    let mut out = Vec::new();
    for page in 0..doc.get().pages().len().max(1) {
        doc.edit().show_page(page);
        if !doc.get().shapes().is_empty() {
            out.push(picture(doc.get(), &fonts, &[])?);
        }
    }
    if out.is_empty() {
        return Err("the diagram is empty".into());
    }
    Ok(out)
}

/// The diagram (or `ids` of it, and what belongs to them) as SVG.
fn picture(m: &dyn Model, fonts: &Fonts, ids: &[Id]) -> Result<String, String> {
    use base64::Engine;
    let wanted: HashSet<&Id> = ids.iter().collect();
    let shapes: Vec<&model::Shape> = m
        .shapes()
        .iter()
        .filter(|s| ids.is_empty() || wanted.contains(&s.id) || wanted.contains(&m.owner(&s.id)))
        .collect();
    let hand = shapes.iter().flat_map(|s| s.items.iter()).any(|i| {
        let nex_diagram::geom::Item::Text(t) = i else {
            return false;
        };
        t.spans
            .iter()
            .any(|s| s.face == nex_diagram::geom::Face::Hand)
    });
    // the handwriting goes along: nobody has it installed
    let css = if hand {
        format!(
            "@font-face{{font-family:Excalifont;src:url(data:font/ttf;base64,{})}}",
            base64::engine::general_purpose::STANDARD.encode(nex_diagram::HAND)
        )
    } else {
        String::new()
    };
    let look = nex_diagram::svg::Look {
        background: Some(m.background().unwrap_or(Color::WHITE)),
        fonts: [
            "Excalifont, cursive",
            "Arial, Helvetica, Liberation Sans, Arimo, sans-serif",
            "Arial, Helvetica, Liberation Sans, Arimo, sans-serif",
            "Hack, Cascadia Code, Consolas, monospace",
        ],
        css: &css,
        ..Default::default()
    };
    nex_diagram::svg::write(shapes.into_iter(), &**fonts, &look)
        .map(|(svg, _, _)| svg)
        .ok_or_else(|| "The diagram is empty".to_string())
}

fn pixels(svg: &str) -> Result<egui::ColorImage, String> {
    let tree = crate::md_images::parse_svg(svg.as_bytes())?;
    crate::md_images::rasterize_svg(&tree, 2.0)
}

fn png(image: &egui::ColorImage) -> Result<Vec<u8>, String> {
    let [w, h] = image.resolution().map(|v| v as u32);
    let raw: Vec<u8> = image
        .pixels()
        .iter()
        .flat_map(|p| p.to_srgba_unmultiplied())
        .collect();
    let image = image::RgbaImage::from_raw(w, h, raw).ok_or("the picture is too large")?;
    let mut out = std::io::Cursor::new(Vec::new());
    image
        .write_to(&mut out, image::ImageFormat::Png)
        .map_err(|e| e.to_string())?;
    Ok(out.into_inner())
}

fn delete(view: &mut View) {
    let ids = std::mem::take(&mut view.selected);
    if ids.is_empty() {
        return;
    }
    if let Some(m) = view.edit() {
        m.remove(&ids);
    }
}

fn duplicate(view: &mut View) {
    let ids = view.selected.clone();
    if ids.is_empty() {
        return;
    }
    if let Some(m) = view.edit() {
        let what = m.copy(&ids);
        if let Some(new) = m.paste(&what, None) {
            view.select(new);
        }
    }
}

/// Lines the selected shapes up; a group moves as a whole.
fn line_up(view: &mut View, how: LineUp) {
    let Some(all) = view.frame() else {
        return;
    };
    let ids = view.selected.clone();
    let Some(m) = view.edit() else {
        return;
    };
    let mut parts: Vec<(Vec<Id>, R)> = Vec::new();
    let mut taken: HashSet<Id> = HashSet::new();
    for id in &ids {
        if taken.contains(id) {
            continue;
        }
        let mut part: Vec<Id> = m.group_of(id);
        part.retain(|i| ids.contains(i));
        taken.extend(part.iter().cloned());
        if let Some(b) = frame_of(part.iter().filter_map(|i| m.shape(i))) {
            parts.push((part, b));
        }
    }
    if parts.len() < 2 {
        return;
    }
    let across = how == LineUp::Across;
    if across || how == LineUp::Down {
        // the same gap between them
        let from = |b: &R| if across { b.x } else { b.y };
        let long = |b: &R| if across { b.w } else { b.h };
        parts.sort_by(|a, b| from(&a.1).total_cmp(&from(&b.1)));
        let used: f64 = parts.iter().map(|q| long(&q.1)).sum();
        let gap = (long(&all) - used) / (parts.len() - 1) as f64;
        let mut at = from(&all);
        for (ids, b) in &parts {
            let d = at - from(b);
            m.translate(ids, if across { p(d, 0.0) } else { p(0.0, d) });
            at += long(b) + gap;
        }
        return;
    }
    for (ids, b) in &parts {
        let by = match how {
            LineUp::Left => p(all.x - b.x, 0.0),
            LineUp::Center => p(all.center().x - b.center().x, 0.0),
            LineUp::Right => p(all.right() - b.right(), 0.0),
            LineUp::Top => p(0.0, all.y - b.y),
            LineUp::Middle => p(0.0, all.center().y - b.center().y),
            _ => p(0.0, all.bottom() - b.bottom()),
        };
        m.translate(ids, by);
    }
}

/// Asks for a picture file and puts it in the middle of the view.
#[cfg(not(target_arch = "wasm32"))]
fn insert_picture(app: &mut App, ctx: &egui::Context, view: &mut View) {
    let mut dlg = rfd::FileDialog::new()
        .set_title("Insert Picture")
        .add_filter("Pictures", &["png", "jpg", "jpeg", "gif", "webp", "svg"]);
    if let Some(dir) = crate::file_prefs::dialog_dir(app) {
        dlg = dlg.set_directory(dir);
    }
    let Some(path) = dlg.pick_file() else {
        return;
    };
    let asked = path.clone();
    let done = crate::drives::ask(&path, move || {
        std::fs::read(&asked).map_err(|e| e.to_string())
    });
    let done = done
        .unwrap_or_else(|| Err("its drive does not answer".into()))
        .and_then(|data| add_picture(view, data, None));
    if let Err(e) = done {
        app.notify(ctx, format!("{}: {e}", path.display()));
    }
}

/// The browser hands it over later: see [`arrived`].
#[cfg(target_arch = "wasm32")]
fn insert_picture(app: &mut App, ctx: &egui::Context, _: &mut View) {
    let tab = app.tabs[app.active].id;
    pick(ctx, Picked::Picture(tab));
}

/// Adds the picture in `data`, no larger than the view, with its middle at
/// `at`.
fn add_picture(view: &mut View, data: Vec<u8>, at: Option<P>) -> Result<(), String> {
    let mime = excalidraw::sniff(&data);
    let (w, h) = if mime == "image/svg+xml" {
        let s = crate::apart::svg_size(&data)?;
        (f64::from(s.x), f64::from(s.y))
    } else {
        let (w, h) = image::ImageReader::new(std::io::Cursor::new(&data))
            .with_guessed_format()
            .map_err(|e| e.to_string())?
            .into_dimensions()
            .map_err(|e| e.to_string())?;
        (f64::from(w), f64::from(h))
    };
    let shown = view.at().back_rect(view.area);
    let k = (shown.w * 0.6 / w).min(shown.h * 0.6 / h).min(1.0);
    let c = at.unwrap_or_else(|| shown.center());
    let b = R {
        x: (c.x - w * k / 2.0).round(),
        y: (c.y - h * k / 2.0).round(),
        w: w * k,
        h: h * k,
    };
    let new = model::New::Image(Arc::new(data), mime, b);
    if let Some(id) = view.edit().and_then(|m| m.add(new)) {
        view.select(vec![id]);
        view.tool = Tool::Select;
    }
    Ok(())
}

#[cfg(test)]
mod tests;
