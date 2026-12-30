//! Beyond Notepad++: UMLet diagrams, `.uxf` files, shown and edited in
//! their tab. The files are the ones UMLet reads and writes; the code that
//! draws and edits them is NotepadEX's own (crate `nex-umlet` and this
//! module).
//!
//! - The palettes at the top right hold the elements: double-click one to
//!   add it, or drag it where it belongs. The text below says what the
//!   selected element looks like: its lines are shown, `bg=red` or
//!   `lt=<<-` set a property. Ctrl+Space completes them, "+ Property"
//!   lists them.
//! - Drag an element to move it (on a grid of 10 points), its edges and
//!   corners to resize it. Relations stay on the elements they touch;
//!   with Shift held they stay where they are. Double-click an element to
//!   duplicate it.
//! - Drag a relation's points, or drag the line itself to bend it. A bend
//!   pulled straight goes away. The square in the middle moves the whole
//!   relation.
//! - Ctrl+click selects more, Ctrl+drag on the background selects with a
//!   rectangle. G groups the selection, U ungroups it.
//! - Drag the background to move around, Ctrl+wheel to zoom.
//!
//! Every change is written back into the document as XML, so saving, undo,
//! and the dirty marker work as for any file. "Open as Text"
//! shows the XML.

#[cfg(not(target_arch = "wasm32"))]
pub mod cli;
mod edit;
mod export;
pub mod paint;
mod side;
mod view;

use crate::app::App;
use crate::tint::Tint;
use edit::Line;
use export::Format;
pub use export::{draw_svg, pdf};
use nex_umlet::export::Layer;
use nex_umlet::{pt, Diagram, Element, Pt};
use std::collections::{HashMap, HashSet};
pub use view::show;

pub const CMD_NEW: i32 = 912_500;
pub const CMD_AS_TEXT: i32 = 912_501;
const CMD_DELETE: i32 = 912_502;
const CMD_SELECT_ALL: i32 = 912_503;
const CMD_COPY: i32 = 912_504;
const CMD_CUT: i32 = 912_505;
const CMD_DUPLICATE: i32 = 912_506;
const CMD_ZOOM_IN: i32 = 912_507;
const CMD_ZOOM_OUT: i32 = 912_508;
const CMD_ZOOM_FIT: i32 = 912_509;
const CMD_ZOOM_RESET: i32 = 912_510;
const CMD_GROUP: i32 = 912_511;
const CMD_UNGROUP: i32 = 912_512;
const CMD_FIND: i32 = 912_513;
const CMD_FIND_NEXT: i32 = 912_514;
const CMD_FIND_PREVIOUS: i32 = 912_515;
const CMD_FRONT: i32 = 912_516;
const CMD_BACK: i32 = 912_517;
const CMD_COPY_IMAGE: i32 = 912_518;
const CMD_PANELS: i32 = 912_519;
const CMD_WHITE: i32 = 912_520;
const CMD_TO_PALETTE: i32 = 912_521;
/// The first of [`Format::ALL`], the others after it.
const CMD_EXPORT: i32 = 912_523;
/// The first of [`LINES`], the others after it.
const CMD_LINE_UP: i32 = 912_530;
/// Takes a menu shortcut away from the document while a field has the
/// keyboard (the field has the key).
const CMD_NOTHING: i32 = 912_536;

pub const NEW_TITLE: &str = "New UMLet Diagram";

const LINES: [(&str, Line); 6] = [
    ("Left", Line::Left),
    ("Centre", Line::Center),
    ("Right", Line::Right),
    ("Top", Line::Top),
    ("Middle", Line::Middle),
    ("Bottom", Line::Bottom),
];

pub fn handles(id: i32) -> bool {
    (CMD_NEW..=CMD_NOTHING).contains(&id)
}

pub fn palette_entries() -> impl Iterator<Item = (String, i32)> {
    let exports = Format::ALL.iter().enumerate().map(|(i, f)| {
        (
            format!("UMLet: Export as {}", f.extension().to_uppercase()),
            CMD_EXPORT + i as i32,
        )
    });
    let lines = LINES
        .iter()
        .enumerate()
        .map(|(i, (name, _))| (format!("UMLet: Align {name}"), CMD_LINE_UP + i as i32));
    [
        ("File: New UMLet Diagram", CMD_NEW),
        ("UMLet: Show as Text / as Diagram", CMD_AS_TEXT),
        ("UMLet: Group", CMD_GROUP),
        ("UMLet: Ungroup", CMD_UNGROUP),
        ("UMLet: Bring to Front", CMD_FRONT),
        ("UMLet: Send to Back", CMD_BACK),
        ("UMLet: Find in Diagram", CMD_FIND),
        ("UMLet: Add Selection to My Palette", CMD_TO_PALETTE),
        ("UMLet: Copy as Picture", CMD_COPY_IMAGE),
        ("UMLet: Show / Hide Palettes and Properties", CMD_PANELS),
        ("UMLet: White Background On / Off", CMD_WHITE),
        ("UMLet: Zoom to Fit", CMD_ZOOM_FIT),
        ("UMLet: Actual Size", CMD_ZOOM_RESET),
    ]
    .into_iter()
    .map(|(t, id)| (t.to_string(), id))
    .chain(lines)
    .chain(exports)
}

/// What a diagram is drawn with, in the colours of `tint`.
fn layers(d: &Diagram, tint: &Tint) -> Vec<Layer> {
    use nex_umlet::Shape;
    let mut all = nex_umlet::export::layers(d, &nex_umlet::Look::PRINT);
    for s in all.iter_mut().flat_map(|l| &mut l.shapes) {
        match s {
            Shape::Path { fill, stroke, .. } => {
                *fill = fill.map(|c| tint.rgba(c));
                if let Some(s) = stroke {
                    s.color = tint.rgba(s.color);
                }
            }
            Shape::Text(t) => t.color = tint.rgba(t.color),
        }
    }
    all
}

/// Diagrams are drawn anew when they or the colours change.
#[derive(Default)]
struct Drawing(Option<(Tint, Vec<Layer>)>);

impl Drawing {
    fn of(&mut self, d: &Diagram, tint: Tint) -> &[Layer] {
        if self.0.as_ref().is_none_or(|(c, _)| *c != tint) {
            self.0 = Some((tint, layers(d, &tint)));
        }
        self.0.as_ref().map_or(&[], |(_, l)| l)
    }
}

/// The diagrams of the open tabs, and the panels beside them.
#[derive(Default)]
pub struct Boards {
    /// Tabs shown as XML (by tab id).
    pub as_text: HashSet<u64>,
    views: HashMap<u64, View>,
    side: side::Side,
    /// The diagrams' font, once found.
    pub faces: Option<paint::Faces>,
}

enum Drag {
    Pan,
    Move {
        held: edit::Held,
        from: Pt,
        by: Pt,
    },
    Resize {
        held: edit::Held,
        side: (i8, i8),
        from: Pt,
    },
    /// Point `k` of a relation.
    Bend {
        relation: usize,
        k: usize,
        points: Vec<Pt>,
    },
    Lasso {
        from: Pt,
        to: Pt,
        keep: Vec<usize>,
    },
}

struct View {
    /// The document revision the diagram was read from.
    revision: u64,
    diagram: Result<Diagram, String>,
    drawing: Drawing,
    /// Where the diagram's origin is, from the top left of its area.
    pan: egui::Vec2,
    zoom: f32,
    /// Fit the diagram to the tab on the next frame.
    fit: bool,
    /// The selected elements, in order.
    selected: Vec<usize>,
    drag: Option<Drag>,
    /// The diagram's area last frame.
    area: egui::Rect,
    /// Where the pointer was last over the diagram.
    pointer: Option<Pt>,
    find: Option<Find>,
    /// The last change came from typing: when, in what, and the revision
    /// it made. More of it joins that undo step.
    typed: Option<(f64, Vec<usize>, u64)>,
}

#[derive(Default)]
struct Find {
    text: String,
    focused: bool,
}

/// What a frame did to the diagram.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
enum Change {
    #[default]
    None,
    Typed,
    Done,
}

impl View {
    fn new() -> View {
        View {
            revision: u64::MAX,
            diagram: Ok(Diagram::default()),
            drawing: Drawing::default(),
            pan: egui::Vec2::ZERO,
            zoom: 1.0,
            fit: true,
            selected: Vec::new(),
            drag: None,
            area: egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0)),
            pointer: None,
            find: None,
            typed: None,
        }
    }

    fn at(&self) -> paint::At {
        paint::At {
            origin: self.area.min + self.pan,
            zoom: self.zoom,
        }
    }

    /// The diagram, to change it.
    fn edit(&mut self) -> Option<&mut Diagram> {
        self.drawing = Drawing::default();
        self.diagram.as_mut().ok()
    }

    fn zoom_about(&mut self, new: f32, screen: egui::Pos2) {
        let new = new.clamp(0.1, 8.0);
        let at = self.at().back(screen);
        self.zoom = new;
        let v = egui::vec2(at.x as f32, at.y as f32) * new;
        self.pan = screen - self.area.min - v;
    }

    fn fit_now(&mut self) {
        self.fit = false;
        let Some(b) = self.diagram.as_ref().ok().and_then(Diagram::bounds) else {
            self.zoom = 1.0;
            self.pan = egui::vec2(20.0, 20.0);
            return;
        };
        let room = (self.area.size() - egui::vec2(40.0, 40.0)).max(egui::vec2(50.0, 50.0));
        self.zoom = (room.x / b.w.max(1.0) as f32)
            .min(room.y / b.h.max(1.0) as f32)
            .clamp(0.1, 1.0);
        let c = b.center();
        self.pan = self.area.size() / 2.0 - egui::vec2(c.x as f32, c.y as f32) * self.zoom;
    }

    /// Moves the diagram until `r` shows.
    fn reveal(&mut self, r: &nex_umlet::Rect) {
        let s = self.at().rect(r);
        if !self.area.shrink(10.0).contains_rect(s) {
            self.pan += self.area.center() - s.center();
        }
    }

    /// Puts copies of `elements` in the diagram, moved by `by`, and
    /// selects them.
    fn insert(&mut self, elements: &[Element], by: Pt) -> bool {
        let Some(d) = self.edit().filter(|_| !elements.is_empty()) else {
            return false;
        };
        let added = d.insert(elements, by);
        self.selected = added.collect();
        true
    }

    /// Selects the next (or previous) element the search finds.
    fn find_next(&mut self, forward: bool) -> Option<bool> {
        let needle = self.find.as_ref()?.text.clone();
        let d = self.diagram.as_ref().ok()?;
        let found = edit::find(d, &needle);
        if found.is_empty() {
            return Some(false);
        }
        let n = found.len();
        let now = match self.selected[..] {
            [one] => found.iter().position(|i| *i == one),
            _ => None,
        };
        let next = found[match (now, forward) {
            (Some(k), true) => (k + 1) % n,
            (Some(k), false) => (k + n - 1) % n,
            (None, true) => 0,
            (None, false) => n - 1,
        }];
        let r = d.elements[next].rect;
        self.selected = vec![next];
        self.reveal(&r);
        Some(true)
    }
}

/// Whether tab `index` is a diagram: a `.uxf` file, or an untitled one
/// File > New UMLet Diagram made.
pub fn is_diagram(app: &App, index: usize) -> bool {
    let tab = &app.tabs[index];
    match &tab.doc.path {
        Some(p) => p.extension().is_some_and(|e| e.eq_ignore_ascii_case("uxf")),
        None => tab.untitled.ends_with(".uxf"),
    }
}

/// Whether tab `index` shows its diagram rather than its text.
pub fn shows(app: &App, index: usize) -> bool {
    is_diagram(app, index) && !app.umlet.as_text.contains(&app.tabs[index].id)
}

fn active_index(app: &App) -> Option<usize> {
    (!app.tabs.is_empty())
        .then(|| crate::views::document_index(app, app.active.min(app.tabs.len() - 1)))
}

/// How tab `index` shows its diagram, for a screen reader. The elements
/// are named as `nex-redraw` names them.
pub fn surface(app: &App, index: usize) -> Option<crate::a11y_board::Surface> {
    let view = app.umlet.views.get(&app.tabs[index].id)?;
    Some(crate::a11y_board::Surface {
        area: view.area,
        origin: view.at().origin,
        zoom: view.zoom,
        chosen: view
            .selected
            .iter()
            .map(|i| (format!("e{i}"), None))
            .collect(),
    })
}

/// Selects the first of `ids` that there is, and moves the diagram by `by`.
pub fn choose(app: &mut App, index: usize, ids: &[String], by: egui::Vec2) {
    let Some(view) = app.umlet.views.get_mut(&app.tabs[index].id) else {
        return;
    };
    let count = view.diagram.as_ref().map_or(0, |d| d.elements.len());
    let mut numbers = ids
        .iter()
        .filter_map(|id| id.strip_prefix('e')?.parse().ok());
    view.selected = numbers.find(|i| *i < count).into_iter().collect();
    view.pan += by;
}

/// Whether the active tab shows a diagram.
pub fn active(app: &App) -> bool {
    active_index(app).is_some_and(|i| shows(app, i))
}

/// Where the active tab's diagram is on the screen.
#[cfg(test)]
pub fn place(app: &App) -> paint::At {
    let i = active_index(app).expect("a tab");
    app.umlet.views[&app.tabs[i].id].at()
}

/// Where the palette's elements are on the screen.
#[cfg(test)]
pub fn palette_place(app: &App) -> paint::At {
    app.umlet.side.place.expect("a palette")
}

/// The active tab's diagram as an SVG drawing, for printing.
pub fn drawing(app: &App) -> Option<String> {
    let i = active_index(app).filter(|i| shows(app, *i))?;
    let d = nex_umlet::file::parse(&app.tabs[i].doc.text()).ok()?;
    Some(nex_umlet::export::svg(&d, false))
}

/// The menu commands that act on the diagram instead of the XML while a
/// diagram shows.
pub fn translate(app: &App, ctx: &egui::Context, id: i32) -> Option<i32> {
    use crate::resources::cmd::*;
    if !active(app) {
        return None;
    }
    let field = ctx.memory(|m| m.focused().is_some());
    Some(match id {
        IDM_EDIT_COPY | IDM_EDIT_CUT | IDM_EDIT_PASTE | IDM_EDIT_DELETE | IDM_EDIT_SELECTALL
        | IDM_EDIT_DUP_LINE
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
            .is_some_and(|t| app.umlet.as_text.contains(&t.id)),
        _ => false,
    }
}

/// Forgets the diagrams of closed tabs.
pub fn frame(app: &mut App) {
    if app.umlet.views.is_empty() && app.umlet.as_text.is_empty() {
        return;
    }
    let ids: HashSet<u64> = app.tabs.iter().map(|t| t.id).collect();
    app.umlet.views.retain(|id, _| ids.contains(id));
    app.umlet.as_text.retain(|id| ids.contains(id));
}

/// File > New UMLet Diagram: an untitled `.uxf` tab.
fn new_diagram(app: &mut App) {
    let mut n = 1;
    while app
        .tabs
        .iter()
        .any(|t| t.doc.path.is_none() && t.untitled == format!("new {n}.uxf"))
    {
        n += 1;
    }
    let mut doc = nex_core::Document::new();
    doc.set_text(&Diagram::default().to_xml());
    doc.mark_clean();
    app.push_tab(doc, format!("new {n}.uxf"));
}

/// Writes the diagram back into the document, as one undo step; typing
/// goes on in the step it began.
fn commit(app: &mut App, ctx: &egui::Context, index: usize, view: &mut View, change: Change) {
    /// Typing that pauses this long (in seconds) starts a new undo step.
    const PAUSE: f64 = 1.5;
    if change == Change::None {
        return;
    }
    let tab = &mut app.tabs[index];
    if tab.view.read_only {
        // read back what the file says
        view.revision = u64::MAX;
        app.notify(ctx, "The diagram is read-only");
        return;
    }
    let Ok(d) = &view.diagram else {
        return;
    };
    let text = d.to_xml();
    let now = ctx.input(|i| i.time);
    let typed = change == Change::Typed;
    let goes_on = view.typed.as_ref().is_some_and(|(at, what, rev)| {
        typed && now - at < PAUSE && *what == view.selected && *rev == tab.doc.revision()
    });
    if goes_on {
        tab.doc.undo();
    }
    tab.doc.set_text(&text);
    view.revision = tab.doc.revision();
    view.typed = typed.then(|| (now, view.selected.clone(), view.revision));
}

/// Reads the document again when it changed (an undo, an edit as text, a
/// newer file on disk).
fn sync(app: &App, index: usize, view: &mut View) {
    let doc = &app.tabs[index].doc;
    let rev = doc.revision();
    if view.revision == rev {
        return;
    }
    view.revision = rev;
    let before = view.diagram.as_ref().map_or(0, |d| d.elements.len());
    view.diagram = nex_umlet::file::parse(&doc.text());
    view.drawing = Drawing::default();
    view.drag = None;
    if view.diagram.as_ref().map_or(0, |d| d.elements.len()) != before {
        view.selected.clear();
    }
}

pub fn run(app: &mut App, ctx: &egui::Context, id: i32) {
    match id {
        CMD_NEW => return new_diagram(app),
        CMD_NOTHING => return,
        CMD_PANELS => return app.umlet.side.toggle_hidden(),
        CMD_WHITE => return app.umlet.side.toggle_white(),
        _ => {}
    }
    let Some(index) = active_index(app) else {
        return;
    };
    let tab_id = app.tabs[index].id;
    if !is_diagram(app, index) {
        app.notify(ctx, "The document is not a UMLet diagram (.uxf)");
        return;
    }
    if id == CMD_AS_TEXT {
        if !app.umlet.as_text.remove(&tab_id) {
            app.umlet.as_text.insert(tab_id);
        }
        return;
    }
    if !shows(app, index) {
        return;
    }
    let mut view = app.umlet.views.remove(&tab_id).unwrap_or_else(View::new);
    sync(app, index, &mut view);
    if act(app, ctx, index, &mut view, id) {
        commit(app, ctx, index, &mut view, Change::Done);
    }
    app.umlet.views.insert(tab_id, view);
}

/// Runs command `id` on the diagram. Returns whether it changed.
fn act(app: &mut App, ctx: &egui::Context, index: usize, view: &mut View, id: i32) -> bool {
    let ids = view.selected.clone();
    let line = (id - CMD_LINE_UP) as usize;
    if let Some((_, line)) = LINES.get(line).filter(|_| id >= CMD_LINE_UP) {
        return view.edit().is_some_and(|d| edit::line_up(d, &ids, *line));
    }
    let format = (id - CMD_EXPORT) as usize;
    if let Some(f) = Format::ALL.get(format).filter(|_| id >= CMD_EXPORT) {
        if let Ok(d) = &view.diagram {
            save_as(app, ctx, index, d, *f);
        }
        return false;
    }
    match id {
        CMD_DELETE => delete(view),
        CMD_SELECT_ALL => {
            if let Ok(d) = &view.diagram {
                view.selected = (0..d.elements.len()).collect();
            }
            false
        }
        CMD_COPY | CMD_CUT => match &view.diagram {
            Ok(d) if !ids.is_empty() => {
                ctx.copy_text(d.part(&ids).to_xml());
                id == CMD_CUT && delete(view)
            }
            _ => false,
        },
        CMD_DUPLICATE => duplicate(view),
        CMD_ZOOM_IN | CMD_ZOOM_OUT => {
            let z = crate::image_view::zoom_step(view.zoom, id == CMD_ZOOM_IN);
            view.zoom_about(z, view.area.center());
            false
        }
        CMD_ZOOM_RESET => {
            view.zoom_about(1.0, view.area.center());
            false
        }
        CMD_ZOOM_FIT => {
            view.fit_now();
            false
        }
        CMD_GROUP => {
            if ids.len() < 2 {
                app.notify(
                    ctx,
                    crate::shortcuts::shown("Select the elements to group first (Ctrl+click)"),
                );
                return false;
            }
            view.edit().is_some_and(|d| {
                d.make_group(&ids);
                true
            })
        }
        CMD_UNGROUP => view.edit().is_some_and(|d| {
            let grouped = ids.iter().any(|i| d.elements[*i].group().is_some());
            for i in &ids {
                d.elements[*i].set_value("group", None);
            }
            grouped
        }),
        CMD_FRONT | CMD_BACK => {
            !ids.is_empty()
                && view.edit().is_some_and(|d| {
                    to_layer(d, &ids, id == CMD_FRONT);
                    true
                })
        }
        CMD_FIND => {
            let find = view.find.get_or_insert_default();
            find.focused = false;
            false
        }
        CMD_FIND_NEXT | CMD_FIND_PREVIOUS => {
            if view.find.is_none() {
                view.find = Some(Find::default());
            } else if view.find_next(id == CMD_FIND_NEXT) == Some(false) {
                app.notify(ctx, "Not found in the diagram");
            }
            false
        }
        CMD_COPY_IMAGE => {
            let what = match &view.diagram {
                Ok(d) if ids.is_empty() => export::picture(d),
                Ok(d) => export::picture(&d.part(&ids)),
                Err(e) => Err(e.clone()),
            };
            match what {
                Ok(image) => {
                    ctx.copy_image(image);
                    app.notify(ctx, "Copied as a picture");
                }
                Err(e) => app.notify(ctx, e),
            }
            false
        }
        CMD_TO_PALETTE => {
            if ids.is_empty() {
                app.notify(ctx, "Select the elements to add to the palette first");
            } else if let Ok(d) = &view.diagram {
                let note = match app.umlet.side.add_own(&d.part(&ids).elements) {
                    Ok(()) => crate::said!("Added to {}", side::OWN),
                    Err(e) => e,
                };
                app.notify(ctx, note);
            }
            false
        }
        _ => false,
    }
}

fn delete(view: &mut View) -> bool {
    let ids = std::mem::take(&mut view.selected);
    if ids.is_empty() {
        return false;
    }
    view.edit().is_some_and(|d| {
        edit::remove(d, &ids);
        true
    })
}

fn duplicate(view: &mut View) -> bool {
    let copies = match &view.diagram {
        Ok(d) => d.part(&view.selected).elements,
        Err(_) => return false,
    };
    view.insert(&copies, pt(20.0, 20.0))
}

/// Puts elements `ids` above (or below) every other one.
fn to_layer(d: &mut Diagram, ids: &[usize], front: bool) {
    let others = (0..d.elements.len())
        .filter(|i| !ids.contains(i))
        .map(|i| d.elements[i].layer());
    let layer = if front {
        others.max().map_or(0, |l| l + 1)
    } else {
        others.min().map_or(0, |l| l - 1)
    };
    for i in ids {
        d.elements[*i].set_value("layer", Some(&layer.to_string()));
    }
}

/// The diagram pasted as `text`; other text becomes a text element.
fn pasted(text: &str) -> Vec<Element> {
    let text = text.trim();
    if text.starts_with('<') && text.contains("diagram") {
        if let Ok(d) = nex_umlet::file::parse(text) {
            return d.elements;
        }
    }
    if text.is_empty() {
        return Vec::new();
    }
    let text = format!("{}\nstyle=wordwrap", text.replace('\r', ""));
    let lines = text.lines().count() as f64;
    let rect = nex_umlet::Rect::new(0.0, 0.0, 300.0, (lines * 20.0).clamp(40.0, 400.0));
    vec![Element::new("UMLNote", rect, &text)]
}

/// Asks where the export goes, and writes it.
fn save_as(app: &mut App, ctx: &egui::Context, index: usize, d: &Diagram, f: Format) {
    match export::bytes(d, f) {
        Ok(b) => save_bytes(app, ctx, index, &b, f.name(), f.extension()),
        Err(e) => app.dialogs.message("Export", e),
    }
}

/// Asks where an export of tab `index` goes, and writes `bytes` there.
pub fn save_bytes(
    app: &mut App,
    ctx: &egui::Context,
    index: usize,
    bytes: &[u8],
    kind: &str,
    extension: &str,
) {
    let tab = &app.tabs[index];
    let name = std::path::Path::new(&tab.name())
        .with_extension(extension)
        .to_string_lossy()
        .into_owned();
    #[cfg(not(target_arch = "wasm32"))]
    {
        let folder = tab
            .doc
            .path
            .as_ref()
            .and_then(|p| p.parent())
            .map(|p| p.to_path_buf())
            .or_else(|| crate::file_prefs::dialog_dir(app));
        let mut dlg = rfd::FileDialog::new()
            .set_title("Export Diagram")
            .set_file_name(&name)
            .add_filter(kind, &[extension]);
        if let Some(dir) = folder {
            dlg = dlg.set_directory(dir);
        }
        let Some(path) = dlg.save_file() else {
            return;
        };
        match nex_core::safe_write::write(&path, bytes) {
            Ok(()) => app.notify(ctx, crate::said!("Exported to {}", path.display())),
            Err(e) => app
                .dialogs
                .message("Export", format!("{}: {e}", path.display())),
        }
    }
    #[cfg(target_arch = "wasm32")]
    {
        // the browser asks for no type
        let _ = kind;
        crate::platform::download(&name, bytes);
        app.notify(ctx, crate::said!("Downloaded {name}"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pastes_diagrams_and_text() {
        let d = nex_umlet::palettes::PALETTES[1].diagram();
        assert_eq!(pasted(&d.to_xml()).len(), d.elements.len());
        let note = pasted("a line\r\nanother");
        assert_eq!(note.len(), 1);
        assert!(note[0].text.starts_with("a line\nanother\n"));
        assert!(pasted("  ").is_empty());
    }

    #[test]
    fn front_and_back() {
        let mut d = nex_umlet::palettes::PALETTES[1].diagram();
        let last = d.elements.len() - 1;
        to_layer(&mut d, &[last], true);
        assert_eq!(d.order().last(), Some(&last));
        to_layer(&mut d, &[last], false);
        assert_eq!(d.order().first(), Some(&last));
    }

    #[test]
    fn commands_have_their_own_numbers() {
        let mut ids: Vec<i32> = palette_entries().map(|(_, id)| id).collect();
        let n = ids.len();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), n);
        assert!(ids.iter().all(|i| handles(*i)));
        assert!(CMD_EXPORT + (Format::ALL.len() as i32) <= CMD_LINE_UP);
        assert_eq!(CMD_LINE_UP + LINES.len() as i32, CMD_NOTHING);
    }
}
