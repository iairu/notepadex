//! The tools that change pages: typing over their text, moving their
//! pictures, drawing on them, and what is done with whole pages. The file is
//! changed by [`super::retext`], [`super::draw`] and [`super::pages`].

use super::draw::{self, Drawing, Picture, Pixels, Shape};
use super::look::Rgb;
use super::pages::{From, Order};
use super::retext::{NewLine, Things};
use super::review::{screen, swatch, Did, Edit, Tool};
use super::{Target, View, POINTS};
use crate::app::App;
use crate::scroll_menu::ResponseExt as _;
use egui::{pos2, vec2, Color32, CornerRadius, Pos2, Rect, Sense, Stroke, StrokeKind, Ui, Vec2};
use hayro::hayro_syntax::object::ObjectIdentifier;
use std::collections::HashMap;
use std::sync::mpsc::{channel, Receiver, Sender};

/// The colours to draw and write with.
const COLOURS: [(&str, Rgb); 12] = [
    ("Black", [0.0, 0.0, 0.0]),
    ("Grey", [0.5, 0.5, 0.5]),
    ("White", [1.0, 1.0, 1.0]),
    ("Red", [0.85, 0.11, 0.11]),
    ("Orange", [0.95, 0.5, 0.05]),
    ("Yellow", [1.0, 0.85, 0.15]),
    ("Green", [0.13, 0.6, 0.25]),
    ("Teal", [0.0, 0.55, 0.6]),
    ("Blue", [0.1, 0.35, 0.85]),
    ("Purple", [0.5, 0.2, 0.75]),
    ("Pink", [0.9, 0.3, 0.6]),
    ("Brown", [0.5, 0.3, 0.12]),
];
const WIDTHS: [f32; 8] = [0.5, 1.0, 1.5, 2.0, 3.0, 5.0, 8.0, 12.0];
const SIZES: [f32; 14] = [
    6.0, 8.0, 9.0, 10.0, 11.0, 12.0, 14.0, 16.0, 18.0, 24.0, 32.0, 48.0, 72.0, 96.0,
];
const OPACITIES: [f32; 5] = [1.0, 0.75, 0.5, 0.35, 0.2];

/// What new drawings look like.
#[derive(Clone, PartialEq, Debug)]
pub struct Ink {
    colour: Rgb,
    fill: Option<Rgb>,
    width: f32,
    size: f32,
    opacity: f32,
}

impl Default for Ink {
    fn default() -> Self {
        Ink {
            colour: COLOURS[3].1,
            fill: None,
            width: 2.0,
            size: 14.0,
            opacity: 1.0,
        }
    }
}

/// What is chosen, to be changed: its page, and which of it.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Chosen {
    Line(usize, usize),
    Picture(usize, usize),
    Drawing(usize, ObjectIdentifier),
}

/// Where something is held by the pointer.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Grip {
    All,
    /// A side or a corner: -1, 0 or 1 across and down.
    Edge(i8, i8),
    /// An end of a line.
    End(usize),
}

struct Held {
    what: Chosen,
    grip: Grip,
    by: Vec2,
}

/// What is being typed.
enum What {
    Line(usize, usize),
    /// A text box, new or there already.
    Text(usize, Option<ObjectIdentifier>, Box<Drawing>),
}

struct Typing {
    what: What,
    text: String,
    focus: bool,
}

/// The state of the tools in one tab.
#[derive(Default)]
pub struct Editing {
    /// Their bar is shown.
    pub on: bool,
    things: HashMap<usize, Things>,
    pub chosen: Option<Chosen>,
    typing: Option<Typing>,
    /// What is being drawn: the page, and where the pointer went.
    making: Option<(usize, Vec<Pos2>)>,
    held: Option<Held>,
    /// Drawings that the picture of their page does not have yet.
    ghosts: Vec<(usize, Drawing)>,
}

impl Editing {
    /// Page `i` is another one now. None: all may be.
    pub fn changed(&mut self, i: Option<usize>) {
        match i {
            Some(i) => {
                self.things.remove(&i);
            }
            None => {
                self.things.clear();
                self.chosen = None;
                self.typing = None;
                self.ghosts.clear();
            }
        }
        self.held = None;
    }

    /// There is a new picture of page `i`.
    pub fn drawn(&mut self, i: usize) {
        self.ghosts.retain(|g| g.0 != i);
    }

    pub fn rests(&self) -> bool {
        self.typing.is_none() && self.making.is_none() && self.chosen.is_none()
    }

    /// After a drawing was added or changed: it shows at once.
    pub fn ghost(&mut self, page: usize, d: &Drawing) {
        if d.shape != Shape::Stamp {
            self.ghosts.push((page, d.clone()));
        }
    }
}

impl View {
    fn things(&mut self, i: usize) -> &Things {
        let doc = self.doc.as_ref().ok();
        self.edit
            .things
            .entry(i)
            .or_insert_with(|| doc.map(|d| d.things(i)).unwrap_or_default())
    }

    fn drawing(&self, page: usize, id: ObjectIdentifier) -> Option<&Drawing> {
        self.note(page, id)?.drawing.as_deref()
    }

    /// The chosen drawing.
    fn chosen_drawing(&self) -> Option<(usize, ObjectIdentifier, &Drawing)> {
        match self.edit.chosen {
            Some(Chosen::Drawing(page, id)) => Some((page, id, self.drawing(page, id)?)),
            _ => None,
        }
    }

    /// The bar of the tools is shown or goes.
    pub(super) fn show_tools(&mut self, on: bool) {
        self.edit.on = on;
        self.edit.chosen = None;
        self.edit.held = None;
        self.edit.making = None;
        self.edit.ghosts.clear();
        self.tool = if on { Tool::Change } else { Tool::Select };
        self.crop = None;
        self.selection = None;
    }

    pub(super) fn take_up(&mut self, tool: Tool) {
        if !self.edit.on {
            self.show_tools(true);
        }
        self.edit.chosen = None;
        self.crop = None;
        self.tool = tool;
    }
}

// ----- the bar -----------------------------------------------------------------

/// What was asked for with a button of the bar.
pub enum Asked {
    Pages(PageAction),
    Picture,
    Copy,
    Close,
    /// What the frame is asked to do.
    Crop(super::cut::Asked),
}

fn colour_menu(ui: &mut Ui, label: &str, now: Option<Rgb>, none: bool) -> Option<Option<Rgb>> {
    let name = |c: Rgb| {
        let known = COLOURS.iter().find(|k| near(k.1, c));
        known.map_or("Other", |k| k.0)
    };
    let shown = now.map_or("None", name);
    ui.label(label);
    let button = swatch(
        ui,
        &format!("{label}: {shown}"),
        now.unwrap_or([1.0; 3]),
        false,
    );
    if now.is_none() {
        let r = button.rect.shrink(5.0);
        let red = Stroke::new(1.5, Color32::from_rgb(200, 40, 40));
        ui.painter()
            .line_segment([r.left_bottom(), r.right_top()], red);
    }
    let mut picked = None;
    egui::Popup::menu(&button).show(|ui| {
        for row in COLOURS.chunks(6) {
            ui.horizontal(|ui| {
                for (name, c) in row {
                    if swatch(ui, name, *c, now.is_some_and(|n| near(n, *c))).clicked() {
                        picked = Some(Some(*c));
                        ui.close();
                    }
                }
            });
        }
        if none && ui.button("None").clicked() {
            picked = Some(None);
            ui.close();
        }
    });
    picked
}

fn near(a: Rgb, b: Rgb) -> bool {
    a.iter().zip(b).all(|(a, b)| (a - b).abs() < 0.02)
}

fn number_menu(
    ui: &mut Ui,
    id: &str,
    label: &str,
    now: f32,
    all: &[f32],
    show: impl Fn(f32) -> String,
) -> Option<f32> {
    let mut picked = None;
    let combo = egui::ComboBox::from_id_salt(id)
        .selected_text(show(now))
        .width(58.0)
        .show_ui(ui, |ui| {
            for v in all {
                if ui
                    .selectable_label((v - now).abs() < 0.01, show(*v))
                    .clicked()
                {
                    picked = Some(*v);
                }
            }
        });
    let name = label.to_string();
    combo
        .response
        .ctx
        .accesskit_node_builder(combo.response.id, |n| n.set_label(name));
    combo.response.on_hover_text(label);
    picked
}

/// The second row of buttons.
pub fn bar(ui: &mut Ui, v: &mut View, ink: &mut Ink, did: &mut Did) -> Option<Asked> {
    if v.tool == Tool::Crop {
        return super::cut::bar(ui, v);
    }
    let mut asked = None;
    let mut tool = None;
    let mut button = |ui: &mut Ui, on: Tool, label: &str, tip: &str| {
        if ui
            .selectable_label(v.tool == on, label)
            .on_hover_text(tip)
            .clicked()
        {
            tool = Some(on);
        }
    };
    button(
        ui,
        Tool::Change,
        "Edit Page",
        "Click a line of text to type over it, drag text and pictures to move them",
    );
    ui.separator();
    for (shape, tip) in [
        (Shape::Text, "Click or drag where the text goes"),
        (Shape::Pen, "Draw with the pointer"),
        (
            Shape::Line,
            "Drag from one end to the other. Shift: level or upright",
        ),
        (Shape::Arrow, "Drag to what it points at"),
        (
            Shape::Rectangle,
            "Drag from corner to corner. Shift: a square",
        ),
        (
            Shape::Ellipse,
            "Drag from corner to corner. Shift: a circle",
        ),
    ] {
        let label = match shape {
            Shape::Text => "Text Box",
            Shape::Pen => "Pen",
            shape => shape.name(),
        };
        button(ui, Tool::Draw(shape), label, tip);
    }
    if ui
        .button("Picture…")
        .on_hover_text("Put a picture on the page")
        .clicked()
    {
        asked = Some(Asked::Picture);
    }
    ui.separator();

    // the look: of what is chosen, else of what is drawn next
    let chosen = v.chosen_drawing().map(|(p, id, d)| (p, id, d.clone()));
    let line = match v.edit.chosen {
        Some(Chosen::Line(p, i)) => v.things(p).lines.get(i).cloned().map(|l| (p, i, l)),
        _ => None,
    };
    let mut now = ink.clone();
    if let Some((_, _, d)) = &chosen {
        (now.colour, now.fill) = (d.colour, d.fill);
        (now.width, now.size, now.opacity) = (d.width, d.size, d.opacity);
    }
    if let Some((_, _, l)) = &line {
        (now.colour, now.size) = (l.colour, l.size);
    }
    let shape = match (&chosen, v.tool) {
        (Some((_, _, d)), _) => Some(d.shape),
        (None, Tool::Draw(shape)) => Some(shape),
        _ => None,
    };
    let before = now.clone();
    if shape.is_some_and(|s| s != Shape::Stamp) || line.is_some() {
        if let Some(Some(c)) = colour_menu(ui, "Colour", Some(now.colour), false) {
            now.colour = c;
        }
    }
    if let Some(Shape::Rectangle | Shape::Ellipse | Shape::Text) = shape {
        if let Some(c) = colour_menu(ui, "Fill", now.fill, true) {
            now.fill = c;
        }
    }
    if shape.is_some_and(|s| !matches!(s, Shape::Text | Shape::Stamp)) {
        let show = |v: f32| format!("{v} pt");
        if let Some(w) = number_menu(ui, "pdf_width", "Line width", now.width, &WIDTHS, show) {
            now.width = w;
        }
        let show = |v: f32| format!("{:.0}%", v * 100.0);
        if let Some(o) = number_menu(ui, "pdf_opacity", "Opacity", now.opacity, &OPACITIES, show) {
            now.opacity = o;
        }
    }
    if shape == Some(Shape::Text) || line.is_some() {
        let show = |v: f32| format!("{} pt", (v * 10.0).round() / 10.0);
        if let Some(s) = number_menu(ui, "pdf_size", "Text size", now.size, &SIZES, show) {
            now.size = s;
        }
    }
    if now != before {
        if let Some((page, id, mut d)) = chosen.clone() {
            (d.colour, d.fill) = (now.colour, now.fill);
            (d.width, d.size, d.opacity) = (now.width, now.size, now.opacity);
            if d.shape == Shape::Text {
                d.width = 0.0;
                grow(&mut d);
            }
            did.edits.push(Edit::Draw(page, Some(id), Box::new(d)));
        } else if let Some((page, i, l)) = &line {
            let new = NewLine {
                text: l.text.clone(),
                by: Vec2::ZERO,
                size: (now.size != before.size).then_some(now.size),
                colour: (now.colour != before.colour).then_some(now.colour),
            };
            did.edits.push(Edit::Line(*page, *i, l.text.clone(), new));
        }
        if line.is_none() {
            *ink = now;
        }
    }
    if v.edit.chosen.is_some()
        && ui
            .button("Delete")
            .on_hover_text("Take it off the page (Del)")
            .clicked()
    {
        did.edits.extend(removal(v));
        v.edit.chosen = None;
    }
    ui.separator();
    let here = v.current;
    for (label, tip, by) in [
        ("⟲", "Rotate Page Left", -90),
        ("⟳", "Rotate Page Right", 90),
    ] {
        let turn = ui.button(label).on_hover_text(tip);
        turn.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, tip));
        if turn.clicked() {
            asked = Some(Asked::Pages(PageAction::Turn(vec![here], by)));
        }
    }
    ui.menu_button("Page", |ui| {
        if let Some(action) = page_menu(ui, vec![here], v.page_count()) {
            asked = Some(Asked::Pages(action));
        }
        ui.separator();
        if ui
            .button("Save Clean Copy…")
            .on_hover_text(
                "A copy without earlier versions of what was changed or deleted, \
                 which stay in the file otherwise",
            )
            .clicked()
        {
            asked = Some(Asked::Copy);
            ui.close();
        }
    });
    if ui
        .button("Done")
        .on_hover_text("Close these tools")
        .clicked()
    {
        asked = Some(Asked::Close);
    }
    if let Some(on) = tool {
        v.edit.chosen = None;
        v.tool = if v.tool == on { Tool::Select } else { on };
    }
    asked
}

/// The change that takes what is chosen off the page.
fn removal(v: &mut View) -> Option<Edit> {
    match v.edit.chosen? {
        Chosen::Line(page, i) => {
            let old = v.things(page).lines.get(i)?.text.clone();
            let new = NewLine {
                text: String::new(),
                by: Vec2::ZERO,
                size: None,
                colour: None,
            };
            Some(Edit::Line(page, i, old, new))
        }
        Chosen::Picture(page, i) => {
            let at = *v.things(page).pictures.get(i)?;
            Some(Edit::Picture(page, i, at, None))
        }
        Chosen::Drawing(page, id) => Some(Edit::Remove(page, id)),
    }
}

/// The keys for what is chosen.
pub fn keys(i: &mut egui::InputState, v: &mut View, did: &mut Did) {
    use egui::{Key, Modifiers};
    if v.edit.chosen.is_none() {
        return;
    }
    if i.consume_key(Modifiers::NONE, Key::Delete) || i.consume_key(Modifiers::NONE, Key::Backspace)
    {
        did.edits.extend(removal(v));
        v.edit.chosen = None;
        return;
    }
    if i.consume_key(Modifiers::NONE, Key::Escape) {
        v.edit.chosen = None;
        return;
    }
    let mut by = Vec2::ZERO;
    // (without Shift last: it takes the keys with Shift too)
    for (modifiers, far) in [(Modifiers::SHIFT, 10.0), (Modifiers::NONE, 1.0)] {
        for (key, dir) in [
            (Key::ArrowLeft, vec2(-1.0, 0.0)),
            (Key::ArrowRight, vec2(1.0, 0.0)),
            (Key::ArrowUp, vec2(0.0, -1.0)),
            (Key::ArrowDown, vec2(0.0, 1.0)),
        ] {
            by += dir * far * i.count_and_consume_key(modifiers, key) as f32;
        }
    }
    if by != Vec2::ZERO {
        let held = Held {
            what: v.edit.chosen.unwrap(),
            grip: Grip::All,
            by,
        };
        did.edits.extend(moved(v, &held));
    }
}

// ----- over the pages -----------------------------------------------------------

fn colour32(c: Rgb, opacity: f32) -> Color32 {
    let part = |v: f64| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    Color32::from_rgb(part(c[0]), part(c[1]), part(c[2])).gamma_multiply(opacity.clamp(0.0, 1.0))
}

/// Draws `d` as the file will have it, on the page at `page`.
fn paint(ui: &Ui, page: Rect, zoom: f32, d: &Drawing) {
    let k = POINTS * zoom;
    let at = |p: &Pos2| page.min + p.to_vec2() * k;
    let p = ui.painter().with_clip_rect(page.intersect(ui.clip_rect()));
    let colour = colour32(d.colour, d.opacity);
    let stroke = Stroke::new((d.width * k).max(0.5), colour);
    let fill = d
        .fill
        .map_or(Color32::TRANSPARENT, |c| colour32(c, d.opacity));
    let r = screen(page, zoom, d.rect);
    match d.shape {
        Shape::Pen | Shape::Line | Shape::Arrow => {
            for s in &d.strokes {
                let points: Vec<Pos2> = s.iter().map(at).collect();
                if let [dot] = points[..] {
                    p.circle_filled(dot, stroke.width / 2.0, colour);
                }
                if let (Shape::Arrow, [a, b]) = (d.shape, &s[..]) {
                    for side in Drawing::head(*a, *b, d.width) {
                        p.line_segment([at(&side), at(b)], stroke);
                    }
                }
                p.add(egui::Shape::line(points, stroke));
            }
        }
        Shape::Rectangle => {
            p.rect(r, CornerRadius::ZERO, fill, stroke, StrokeKind::Inside);
        }
        Shape::Ellipse => {
            p.add(egui::epaint::EllipseShape {
                center: r.center(),
                radius: (r.size() - Vec2::splat(stroke.width)) / 2.0,
                fill,
                stroke,
                angle: 0.0,
            });
        }
        Shape::Text => {
            p.rect_filled(r, 0.0, fill);
            let font = crate::dialog::content_font(p.ctx(), d.size * k);
            let galley = p.layout(d.text.clone(), font, colour, (r.width() - 4.0 * k).max(1.0));
            p.galley(r.min + Vec2::splat(2.0 * k), galley, colour);
        }
        Shape::Stamp => {
            let grey = Color32::from_gray(128);
            p.rect(
                r,
                CornerRadius::ZERO,
                grey.gamma_multiply(0.25),
                Stroke::new(1.0, grey),
                StrokeKind::Inside,
            );
        }
    }
}

/// How `d` is after it was held.
fn reshaped(d: &Drawing, grip: Grip, by: Vec2) -> Drawing {
    let mut new = d.clone();
    match grip {
        Grip::All => new.move_by(by),
        Grip::Edge(..) => new.fit(resized(d.bounds(), grip, by)),
        Grip::End(n) => {
            if let Some(p) = new.strokes.first_mut().and_then(|s| s.get_mut(n)) {
                *p += by;
            }
        }
    }
    new
}

fn resized(r: Rect, grip: Grip, by: Vec2) -> Rect {
    let Grip::Edge(x, y) = grip else {
        return r.translate(by);
    };
    const LEAST: f32 = 4.0;
    let mut r = r;
    match x {
        -1 => r.min.x = (r.min.x + by.x).min(r.max.x - LEAST),
        1 => r.max.x = (r.max.x + by.x).max(r.min.x + LEAST),
        _ => {}
    }
    match y {
        -1 => r.min.y = (r.min.y + by.y).min(r.max.y - LEAST),
        1 => r.max.y = (r.max.y + by.y).max(r.min.y + LEAST),
        _ => {}
    }
    r
}

/// With the corner of a picture its shape stays.
fn in_shape(old: Rect, new: Rect, grip: Grip) -> Rect {
    let Grip::Edge(x, y) = grip else {
        return new;
    };
    if x == 0 || y == 0 {
        return new;
    }
    let k = (new.width() / old.width().max(0.1)).max(new.height() / old.height().max(0.1));
    let size = old.size() * k;
    let left = if x < 0 { new.max.x - size.x } else { new.min.x };
    let top = if y < 0 { new.max.y - size.y } else { new.min.y };
    Rect::from_min_size(pos2(left, top), size)
}

/// The change that holding it there makes.
fn moved(v: &mut View, held: &Held) -> Option<Edit> {
    match held.what {
        Chosen::Line(page, i) => {
            let old = v.things(page).lines.get(i)?.text.clone();
            let new = NewLine {
                text: old.clone(),
                by: held.by,
                size: None,
                colour: None,
            };
            Some(Edit::Line(page, i, old, new))
        }
        Chosen::Picture(page, i) => {
            let old = *v.things(page).pictures.get(i)?;
            let new = in_shape(old, resized(old, held.grip, held.by), held.grip);
            Some(Edit::Picture(page, i, old, Some(new)))
        }
        Chosen::Drawing(page, id) => {
            let old = v.drawing(page, id)?;
            let new = match old.shape {
                Shape::Stamp => {
                    let to = resized(old.rect, held.grip, held.by);
                    let mut new = old.clone();
                    new.rect = in_shape(old.rect, to, held.grip);
                    new
                }
                _ => reshaped(old, held.grip, held.by),
            };
            Some(Edit::Draw(page, Some(id), Box::new(new)))
        }
    }
}

const BLUE: Color32 = Color32::from_rgb(0, 100, 220);

/// Follows the pointer that took hold of something.
fn hold(
    ui: &Ui,
    v: &mut View,
    resp: &egui::Response,
    what: Chosen,
    grip: Grip,
    k: f32,
    did: &mut Did,
) {
    if resp.drag_started() {
        v.edit.typing = None;
        v.edit.chosen = Some(what);
        v.edit.held = Some(Held {
            what,
            grip,
            by: Vec2::ZERO,
        });
    }
    let mine = |h: &Held| h.what == what && h.grip == grip;
    if resp.dragged() {
        if let Some(h) = v.edit.held.as_mut().filter(|h| mine(h)) {
            let press = ui.input(|i| i.pointer.press_origin());
            if let (Some(from), Some(to)) = (press, resp.interact_pointer_pos()) {
                h.by = (to - from) / k;
            }
        }
    }
    if resp.drag_stopped() && v.edit.held.as_ref().is_some_and(mine) {
        let h = v.edit.held.take().unwrap();
        if h.by.length() > 0.2 {
            did.edits.extend(moved(v, &h));
        }
    }
}

/// The handles around what is chosen.
fn handles(ui: &mut Ui, v: &mut View, what: Chosen, at: &[(Pos2, Grip)], k: f32, did: &mut Did) {
    for (n, (p, grip)) in at.iter().enumerate() {
        let id = ui.scope_id().with(("pdf_handle", n));
        let resp = ui.interact(
            Rect::from_center_size(*p, Vec2::splat(13.0)),
            id,
            Sense::DRAG,
        );
        if resp.hovered() || resp.dragged() {
            ui.ctx().set_cursor_icon(match grip {
                Grip::Edge(0, _) => egui::CursorIcon::ResizeVertical,
                Grip::Edge(_, 0) => egui::CursorIcon::ResizeHorizontal,
                Grip::Edge(x, y) if x == y => egui::CursorIcon::ResizeNwSe,
                Grip::Edge(..) => egui::CursorIcon::ResizeNeSw,
                _ => egui::CursorIcon::Move,
            });
        }
        ui.painter().rect(
            Rect::from_center_size(*p, Vec2::splat(8.0)),
            1.0,
            Color32::WHITE,
            Stroke::new(1.0, BLUE),
            StrokeKind::Inside,
        );
        hold(ui, v, &resp, what, *grip, k, did);
    }
}

fn around(r: Rect) -> Vec<(Pos2, Grip)> {
    let c = r.center();
    let mut out = Vec::new();
    for (y, py) in [(-1, r.top()), (0, c.y), (1, r.bottom())] {
        for (x, px) in [(-1, r.left()), (0, c.x), (1, r.right())] {
            if x != 0 || y != 0 {
                out.push((pos2(px, py), Grip::Edge(x, y)));
            }
        }
    }
    out
}

/// What of page `i`, which is at `page`, can be changed.
pub fn overlay(
    ui: &mut Ui,
    v: &mut View,
    i: usize,
    page: Rect,
    zoom: f32,
    ink: &Ink,
    did: &mut Did,
) {
    for (_, d) in v.edit.ghosts.iter().filter(|g| g.0 == i) {
        paint(ui, page, zoom, d);
    }
    if let Tool::Draw(shape) = v.tool {
        make(ui, v, i, page, zoom, shape, ink, did);
        type_in(ui, v, i, page, zoom, did);
        return;
    }
    let k = POINTS * zoom;
    // what was cropped off the page is not shown, unless it is taken there
    let clip = match v.edit.held {
        Some(_) => ui.clip_rect(),
        None => ui.clip_rect().intersect(page),
    };
    if v.tool == Tool::Change {
        let things = v.things(i).clone();
        for (n, r) in things.pictures.iter().enumerate() {
            let what = Chosen::Picture(i, n);
            let mut at = screen(page, zoom, *r);
            if let Some(h) = v.edit.held.as_ref().filter(|h| h.what == what) {
                at = screen(page, zoom, in_shape(*r, resized(*r, h.grip, h.by), h.grip));
            }
            if !at.intersects(clip) {
                continue;
            }
            let id = ui.scope_id().with(("pdf_picture", i, n));
            let resp = ui.interact(at.intersect(page), id, Sense::click_and_drag());
            resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Image, true, "Picture"));
            let chosen = v.edit.chosen == Some(what);
            if resp.hovered() || chosen {
                let line = Stroke::new(1.0, BLUE);
                ui.painter().rect_stroke(at, 0.0, line, StrokeKind::Outside);
                ui.ctx().set_cursor_icon(egui::CursorIcon::Move);
            }
            if resp.clicked() {
                v.edit.chosen = Some(what);
            }
            hold(ui, v, &resp, what, Grip::All, k, did);
            if chosen {
                handles(ui, v, what, &around(at), k, did);
            }
        }
        for (n, l) in things.lines.iter().enumerate() {
            let what = Chosen::Line(i, n);
            let typed = matches!(&v.edit.typing, Some(Typing { what: What::Line(p, m), .. }) if (*p, *m) == (i, n));
            let mut at = screen(page, zoom, l.rect);
            if let Some(h) = v.edit.held.as_ref().filter(|h| h.what == what) {
                at = at.translate(h.by * k);
            }
            if !at.intersects(clip) || typed {
                continue;
            }
            let id = ui.scope_id().with(("pdf_line", i, n));
            let resp = ui.interact(at, id, Sense::click_and_drag());
            resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &l.text));
            if resp.hovered() || resp.has_focus() {
                ui.painter().rect_filled(at, 2.0, BLUE.gamma_multiply(0.08));
                ui.ctx().set_cursor_icon(egui::CursorIcon::Text);
            }
            let faint = if resp.hovered() || v.edit.chosen == Some(what) {
                BLUE
            } else {
                BLUE.gamma_multiply(0.3)
            };
            ui.painter().rect_stroke(
                at.expand(1.0),
                1.0,
                Stroke::new(1.0, faint),
                StrokeKind::Outside,
            );
            if resp.clicked() {
                v.edit.chosen = Some(what);
                v.edit.typing = Some(Typing {
                    what: What::Line(i, n),
                    text: l.text.clone(),
                    focus: true,
                });
            }
            hold(ui, v, &resp, what, Grip::All, k, did);
        }
    }
    let notes: Vec<_> = v
        .extras
        .get(&i)
        .iter()
        .flat_map(|e| &e.notes)
        .filter(|n| n.reply_to.is_none())
        .filter_map(|n| Some((n.id?, n.drawing.clone()?)))
        .collect();
    for (id, d) in notes {
        let what = Chosen::Drawing(i, id);
        let typed = matches!(&v.edit.typing, Some(Typing { what: What::Text(_, Some(t), _), .. }) if *t == id);
        if typed {
            continue;
        }
        let held = v.edit.held.as_ref().filter(|h| h.what == what);
        let shown = held.map(|h| match d.shape {
            Shape::Stamp => {
                let mut new = (*d).clone();
                new.rect = in_shape(d.rect, resized(d.rect, h.grip, h.by), h.grip);
                new
            }
            _ => reshaped(&d, h.grip, h.by),
        });
        if let Some(new) = &shown {
            paint(ui, page, zoom, new);
        }
        let shown = shown.as_ref().unwrap_or(&d);
        let at = screen(page, zoom, shown.bounds());
        if !at.intersects(clip) {
            continue;
        }
        let wid = ui.scope_id().with(("pdf_drawing", id.obj_number));
        let resp = ui.interact(at.expand(3.0), wid, Sense::click_and_drag());
        resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, d.shape.name()));
        let chosen = v.edit.chosen == Some(what);
        if resp.hovered() || chosen {
            let line = Stroke::new(1.0, BLUE.gamma_multiply(0.7));
            if !d.shape.has_points() || d.shape == Shape::Pen {
                ui.painter().rect_stroke(at, 0.0, line, StrokeKind::Outside);
            }
            ui.ctx().set_cursor_icon(egui::CursorIcon::Move);
        }
        let mut write = resp.double_clicked() && d.shape == Shape::Text;
        if resp.clicked() {
            v.edit.chosen = Some(what);
        }
        resp.scroll_context_menu(|ui| {
            if d.shape == Shape::Text && ui.button("Edit Text").clicked() {
                write = true;
                ui.close();
            }
            if ui.button("Comment…").clicked() {
                v.open_note(i, id);
                ui.close();
            }
            if ui.button("Delete").clicked() {
                did.edits.push(Edit::Remove(i, id));
                ui.close();
            }
        });
        if write {
            v.edit.typing = Some(Typing {
                what: What::Text(i, Some(id), d.clone()),
                text: d.text.clone(),
                focus: true,
            });
        }
        hold(ui, v, &resp, what, Grip::All, k, did);
        if chosen {
            let at = match d.shape {
                Shape::Line | Shape::Arrow => shown.strokes[0]
                    .iter()
                    .enumerate()
                    .map(|(n, p)| (page.min + p.to_vec2() * k, Grip::End(n)))
                    .collect(),
                _ => around(at),
            };
            handles(ui, v, what, &at, k, did);
        }
    }
    type_in(ui, v, i, page, zoom, did);
}

/// Draws something new with the pointer.
#[allow(clippy::too_many_arguments)]
fn make(
    ui: &mut Ui,
    v: &mut View,
    i: usize,
    page: Rect,
    zoom: f32,
    shape: Shape,
    ink: &Ink,
    did: &mut Did,
) {
    let k = POINTS * zoom;
    let id = ui.scope_id().with(("pdf_draw", i));
    let resp = ui.interact(page, id, Sense::click_and_drag());
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::Crosshair);
    }
    let on = |p: Pos2| ((page.clamp(p) - page.min) / k).to_pos2();
    if resp.drag_started() {
        let from = ui.input(|i| i.pointer.press_origin());
        v.edit.making = from.map(|p| (i, vec![on(p)]));
    }
    if resp.dragged() {
        if let Some((_, points)) = v.edit.making.as_mut().filter(|m| m.0 == i) {
            let shift = ui.input(|i| i.modifiers.shift);
            match shape {
                // all the places it was at since the last frame
                Shape::Pen => {
                    let moved: Vec<Pos2> = ui.input(|i| {
                        let at = |e: &egui::Event| match e {
                            egui::Event::PointerMoved(p) => Some(*p),
                            _ => None,
                        };
                        i.events.iter().filter_map(at).collect()
                    });
                    for p in moved {
                        let p = on(p);
                        if points.last().is_none_or(|l| (*l - p).length() * k > 1.5) {
                            points.push(p);
                        }
                    }
                }
                _ => {
                    if let Some(p) = resp.interact_pointer_pos() {
                        let from = points[0];
                        let mut by = on(p) - from;
                        if shift && shape.has_points() {
                            match by.x.abs() > by.y.abs() {
                                true => by.y = 0.0,
                                false => by.x = 0.0,
                            }
                        } else if shift && shape != Shape::Text {
                            let side = by.x.abs().min(by.y.abs());
                            by = vec2(side.copysign(by.x), side.copysign(by.y));
                        }
                        points.truncate(1);
                        points.push(from + by);
                    }
                }
            }
        }
    }
    let mut new = v
        .edit
        .making
        .as_ref()
        .filter(|m| m.0 == i)
        .map(|(_, points)| drawing(shape, points, ink));
    if let Some(d) = &new {
        if shape == Shape::Text {
            let r = screen(page, zoom, d.rect);
            ui.painter()
                .rect_stroke(r, 0.0, Stroke::new(1.0, BLUE), StrokeKind::Inside);
        } else {
            paint(ui, page, zoom, d);
        }
    }
    if resp.clicked() {
        // a dot, or a box of the usual size
        new = resp
            .interact_pointer_pos()
            .map(|p| drawing(shape, &[on(p)], ink));
    } else if !resp.drag_stopped() {
        return;
    }
    v.edit.making = None;
    let Some(mut d) = new else {
        return;
    };
    if shape == Shape::Text {
        let whole = Rect::from_min_size(Pos2::ZERO, page.size() / k);
        if d.rect.width() < 20.0 {
            let wide = (whole.right() - d.rect.left()).clamp(40.0, 220.0);
            d.rect.set_width(wide);
        }
        grow(&mut d);
        v.edit.typing = Some(Typing {
            what: What::Text(i, None, Box::new(d)),
            text: String::new(),
            focus: true,
        });
        v.tool = Tool::Change;
        return;
    }
    let size = d.bounds().size();
    if shape == Shape::Pen || size.max_elem() > 3.0 {
        did.edits.push(Edit::Draw(i, None, Box::new(d)));
        if shape != Shape::Pen {
            v.tool = Tool::Change;
        }
    }
}

fn drawing(shape: Shape, points: &[Pos2], ink: &Ink) -> Drawing {
    let (from, to) = (points[0], points[points.len() - 1]);
    let strokes = match shape {
        Shape::Pen => vec![points.to_vec()],
        Shape::Line | Shape::Arrow => vec![vec![from, to]],
        _ => Vec::new(),
    };
    Drawing {
        shape,
        strokes,
        rect: Rect::from_two_pos(from, to),
        colour: ink.colour,
        fill: ink.fill.filter(|_| !shape.has_points()),
        width: if shape == Shape::Text { 0.0 } else { ink.width },
        size: ink.size,
        text: String::new(),
        opacity: if shape == Shape::Text {
            1.0
        } else {
            ink.opacity
        },
    }
}

/// Makes a text box as high as its text needs.
fn grow(d: &mut Drawing) {
    let rows = draw::rows(&d.text, d.size, d.rect.width(), d.width);
    let high = rows as f32 * d.size * 1.15 + 6.0;
    if d.rect.height() < high {
        d.rect.max.y = d.rect.min.y + high;
    }
}

/// The text that is being typed on page `i`.
fn type_in(ui: &mut Ui, v: &mut View, i: usize, page: Rect, zoom: f32, did: &mut Did) {
    let k = POINTS * zoom;
    let Some(mut t) = v.edit.typing.take() else {
        return;
    };
    let (r, size, colour, style, fill) = match &t.what {
        What::Line(p, _) | What::Text(p, ..) if *p != i => {
            v.edit.typing = Some(t);
            return;
        }
        What::Line(p, n) => {
            let Some(l) = v.things(*p).lines.get(*n) else {
                return;
            };
            (l.rect, l.size, l.colour, l.style.mono, None)
        }
        What::Text(_, _, d) => (d.rect, d.size, d.colour, false, d.fill),
    };
    let many = matches!(t.what, What::Text(..));
    let at = screen(page, zoom, r);
    let paper = fill.map_or_else(
        || {
            let [r, g, b] = v.paper.colour();
            Color32::from_rgb(r, g, b)
        },
        |c| colour32(c, 1.0),
    );
    let mut ink = colour32(colour, 1.0);
    if fill.is_none() && v.paper == super::paint::Paper::Dark {
        ink = Color32::from_gray(230);
    }
    let size = (size * k).clamp(6.0, 400.0);
    let font = match style {
        true => egui::FontId::monospace(size),
        false => crate::dialog::content_font(ui.ctx(), size),
    };
    let id = ui.scope_id().with("pdf_typing");
    let wide = match many {
        true => at.width(),
        // room for more
        false => {
            let galley = ui
                .painter()
                .layout_no_wrap(t.text.clone(), font.clone(), ink);
            galley.size().x.max(at.width()) + size * 2.0
        }
    };
    let area = Rect::from_min_size(at.min, vec2(wide, at.height()));
    let edit = match many {
        true => egui::TextEdit::multiline(&mut t.text).desired_rows(1),
        false => egui::TextEdit::singleline(&mut t.text),
    };
    let margin = if many {
        Vec2::splat(2.0 * k)
    } else {
        Vec2::ZERO
    };
    let edit = edit
        .id(id)
        .font(font)
        .text_color(ink)
        .background_color(paper)
        .margin(margin)
        .align(egui::Align2::LEFT_CENTER)
        .desired_width(wide - 2.0 * margin.x)
        .min_size(area.size());
    let area = area.expand2(vec2(0.0, 1.0));
    let mut inner = ui.new_child(egui::UiBuilder::new().max_rect(area));
    inner.set_clip_rect(ui.clip_rect());
    let resp = inner.add(edit);
    ui.painter().rect_stroke(
        resp.rect.expand(1.0),
        1.0,
        Stroke::new(1.5, BLUE),
        StrokeKind::Outside,
    );
    resp.ctx
        .accesskit_node_builder(resp.id, |n| n.set_label("Text on the page"));
    if std::mem::take(&mut t.focus) {
        resp.request_focus();
        if let Some(mut state) = egui::TextEdit::load_state(ui.ctx(), id) {
            // at the end, or where it was clicked
            let end = egui::text::CCursor::new(t.text.chars().count());
            state
                .cursor
                .set_char_range(Some(egui::text::CCursorRange::one(end)));
            state.store(ui.ctx(), id);
        }
        v.edit.typing = Some(t);
        return;
    }
    let (escape, send) = ui.input(|i| {
        let send = i.modifiers.command && i.key_pressed(egui::Key::Enter);
        (i.key_pressed(egui::Key::Escape), send)
    });
    if resp.has_focus() && !escape && !send {
        v.edit.typing = Some(t);
        return;
    }
    resp.surrender_focus();
    ui.ctx().request_repaint();
    if escape {
        return;
    }
    did.edits.extend(typed(v, t));
}

/// The change that was typed.
fn typed(v: &mut View, t: Typing) -> Option<Edit> {
    match t.what {
        What::Line(page, n) => {
            let old = v.things(page).lines.get(n)?.text.clone();
            let new = NewLine {
                text: t.text,
                by: Vec2::ZERO,
                size: None,
                colour: None,
            };
            (new.text != old).then_some(Edit::Line(page, n, old, new))
        }
        What::Text(page, id, mut d) => {
            let text = t.text.trim_end().to_string();
            if text.is_empty() {
                return id.map(|id| Edit::Remove(page, id));
            }
            if text == d.text {
                return None;
            }
            d.text = text;
            grow(&mut d);
            Some(Edit::Draw(page, id, d))
        }
    }
}

/// What is being typed becomes a change: a command may save the file.
pub fn take_typed(v: &mut View) -> Option<Edit> {
    let t = v.edit.typing.take()?;
    typed(v, t)
}

// ----- whole pages ----------------------------------------------------------------

/// Something to do with pages.
#[derive(Clone, Debug, PartialEq)]
pub enum PageAction {
    Turn(Vec<usize>, i32),
    Delete(Vec<usize>),
    Duplicate(Vec<usize>),
    /// Puts them before that page.
    Move(Vec<usize>, usize),
    /// An empty page after that one.
    Blank(usize),
    /// Puts a frame on the first of them, to crop them all.
    Crop(Vec<usize>),
    Uncrop(Vec<usize>),
    /// Those of another file after that one.
    Insert(usize),
    Extract(Vec<usize>),
}

/// The menu for `pages`, of `count`.
pub fn page_menu(ui: &mut Ui, pages: Vec<usize>, count: usize) -> Option<PageAction> {
    let mut action = None;
    let last = pages.iter().copied().max()?;
    let many = pages.len() > 1;
    let mut item = |ui: &mut Ui, on: bool, label: &str, make: &dyn Fn() -> PageAction| {
        if ui.add_enabled(on, egui::Button::new(label)).clicked() {
            action = Some(make());
            ui.close();
        }
    };
    let name = |one: &str, more: &str| match many {
        true => format!("{more} ({})", pages.len()),
        false => one.to_string(),
    };
    item(ui, true, "Rotate Right", &|| {
        PageAction::Turn(pages.clone(), 90)
    });
    item(ui, true, "Rotate Left", &|| {
        PageAction::Turn(pages.clone(), -90)
    });
    item(ui, true, &name("Crop Page…", "Crop Pages…"), &|| {
        PageAction::Crop(pages.clone())
    });
    item(ui, true, "Remove Crop", &|| {
        PageAction::Uncrop(pages.clone())
    });
    ui.separator();
    item(
        ui,
        true,
        &name("Duplicate Page", "Duplicate Pages"),
        &|| PageAction::Duplicate(pages.clone()),
    );
    item(
        ui,
        pages.len() < count,
        &name("Delete Page", "Delete Pages"),
        &|| PageAction::Delete(pages.clone()),
    );
    ui.separator();
    item(ui, true, "Insert Blank Page After", &|| {
        PageAction::Blank(last)
    });
    item(ui, true, "Insert Pages from PDF…", &|| {
        PageAction::Insert(last)
    });
    ui.separator();
    item(
        ui,
        true,
        &name("Extract Page…", "Extract Pages…"),
        &|| PageAction::Extract(pages.clone()),
    );
    action
}

/// The new order of `count` pages, and the page to show then.
fn order(action: &PageAction, count: usize, size: (f32, f32)) -> Option<(Vec<From>, usize)> {
    let all = 0..count;
    Some(match action {
        PageAction::Delete(pages) => {
            let left: Vec<From> = all.filter(|i| !pages.contains(i)).map(From::Here).collect();
            let first = pages.iter().min().copied().unwrap_or(0);
            let here = first.min(left.len().saturating_sub(1));
            (left, here)
        }
        PageAction::Duplicate(pages) => {
            let last = pages.iter().max().copied()?;
            let mut new: Vec<From> = all.map(From::Here).collect();
            new.splice(last + 1..last + 1, pages.iter().map(|i| From::Here(*i)));
            (new, last + 1)
        }
        PageAction::Move(pages, before) => {
            let kept = |r: std::ops::Range<usize>| r.filter(|i| !pages.contains(i)).map(From::Here);
            let mut new: Vec<From> = kept(0..*before).collect();
            let here = new.len();
            new.extend(pages.iter().map(|i| From::Here(*i)));
            new.extend(kept(*before..count));
            if new.iter().enumerate().all(|(i, p)| *p == From::Here(i)) {
                return None;
            }
            (new, here)
        }
        PageAction::Blank(after) => {
            let mut new: Vec<From> = all.map(From::Here).collect();
            new.insert(after + 1, From::Blank(size.0, size.1));
            (new, after + 1)
        }
        _ => return None,
    })
}

/// What comes back from a dialog or from a thread.
enum Inbox {
    /// A file with pages, to go after that page.
    Pages(u64, usize, Vec<u8>),
    Picture(u64, usize, Result<Picture, String>),
    /// A file was written, or not.
    Note(String),
}

pub struct Mail(Sender<Inbox>, Receiver<Inbox>);

impl Default for Mail {
    fn default() -> Self {
        let (send, receive) = channel();
        Mail(send, receive)
    }
}

/// Asks for a file, and gives what `then` makes of it to the viewer.
fn pick(
    app: &mut App,
    ctx: &egui::Context,
    title: &str,
    kind: &str,
    extensions: &[&str],
    then: impl Fn(Vec<u8>) -> Inbox + Send + 'static,
) {
    let send = app.pdfs.mail.0.clone();
    let ctx = ctx.clone();
    #[cfg(not(target_arch = "wasm32"))]
    {
        let mut dialog = rfd::FileDialog::new()
            .set_title(title)
            .add_filter(kind, extensions);
        if let Some(dir) = crate::file_prefs::dialog_dir(app) {
            dialog = dialog.set_directory(dir);
        }
        let Some(path) = dialog.pick_file() else {
            return;
        };
        crate::file_prefs::used_path(app, &path);
        std::thread::spawn(move || {
            let mail = match std::fs::read(&path) {
                Ok(bytes) => then(bytes),
                Err(e) => Inbox::Note(format!("{}: {e}", path.display())),
            };
            let _ = send.send(mail);
            ctx.request_repaint();
        });
    }
    #[cfg(target_arch = "wasm32")]
    {
        let _ = (title, kind, extensions);
        crate::platform::pick_files_for(move |_, bytes| {
            let _ = send.send(then(bytes));
            ctx.request_repaint();
        });
    }
}

/// The largest side of a picture that is put on a page, in pixels.
const PICTURE: u32 = 3000;

/// A picture file, ready for a page.
fn read_picture(bytes: Vec<u8>) -> Result<Picture, String> {
    if let Some((size, colours)) = draw::jpeg(&bytes) {
        return Ok(Picture {
            size,
            data: Pixels::Jpeg(colours, bytes),
        });
    }
    let image = crate::apart::picture(&bytes, crate::apart::How::within(PICTURE))?;
    let image = image
        .into_rgba()
        .ok_or("it is of a kind that is not known")?;
    Ok(Picture {
        size: [image.width(), image.height()],
        data: Pixels::Rgba(image.into_raw()),
    })
}

/// Asks for a picture to put on the page shown.
pub fn pick_picture(app: &mut App, ctx: &egui::Context, index: usize) {
    let id = app.tabs[index].id;
    let Some(page) = app.pdfs.views.get(&id).map(|v| v.current) else {
        return;
    };
    let kinds = ["png", "jpg", "jpeg", "gif", "webp", "bmp", "tif", "tiff"];
    pick(
        app,
        ctx,
        "Insert Picture",
        "Pictures",
        &kinds,
        move |bytes| Inbox::Picture(id, page, read_picture(bytes)),
    );
}

/// Does something with pages of the PDF of tab `index`.
pub fn act(app: &mut App, ctx: &egui::Context, index: usize, action: PageAction) {
    let id = app.tabs[index].id;
    let Some(Ok(doc)) = app.pdfs.views.get(&id).map(|v| v.doc.clone()) else {
        return;
    };
    let count = doc.sizes.len();
    match &action {
        PageAction::Turn(pages, by) => {
            super::review::apply(app, ctx, index, Edit::Turn(pages.clone(), *by));
        }
        PageAction::Crop(pages) => {
            if let Some(v) = app.pdfs.views.get_mut(&id) {
                super::cut::start(v, pages);
            }
        }
        PageAction::Uncrop(pages) => {
            super::review::apply(app, ctx, index, Edit::Uncrop(pages.clone()));
        }
        PageAction::Insert(after) => {
            let after = *after;
            let title = "Insert Pages from PDF";
            pick(app, ctx, title, "PDF document", &["pdf"], move |bytes| {
                Inbox::Pages(id, after, bytes)
            });
        }
        PageAction::Extract(pages) => save_as(app, ctx, index, Some(pages.clone())),
        action => {
            let size = match action {
                PageAction::Blank(after) => doc.sizes[(*after).min(count - 1)],
                _ => (0.0, 0.0),
            };
            if let Some((pages, here)) = order(action, count, size) {
                let new = Order { pages, other: None };
                super::review::apply(app, ctx, index, Edit::Order(new, here));
            }
        }
    }
}

/// Saves `pages`, or a clean copy of all, as a file of their own.
pub fn save_as(app: &mut App, ctx: &egui::Context, index: usize, pages: Option<Vec<usize>>) {
    let tab = &app.tabs[index];
    let Some(Ok(doc)) = app.pdfs.views.get(&tab.id).map(|v| v.doc.clone()) else {
        return;
    };
    let name = tab.name();
    let stem = name.rsplit_once('.').map_or(name.as_str(), |(s, _)| s);
    let stem = crate::clipper::file_stem(stem, "document");
    let file = match &pages {
        None => format!("{stem} (clean).pdf"),
        Some(p) => match p[..] {
            [one] => format!("{stem} (page {}).pdf", one + 1),
            _ => format!("{stem} (pages).pdf"),
        },
    };
    #[cfg(not(target_arch = "wasm32"))]
    {
        let title = match &pages {
            None => "Save Clean Copy",
            Some(_) => "Extract Pages",
        };
        let mut dialog = rfd::FileDialog::new()
            .set_title(title)
            .set_file_name(&file)
            .add_filter("PDF document", &["pdf"]);
        let own = tab.doc.path.as_deref().and_then(|p| p.parent());
        let own = own.map(|p| p.to_path_buf());
        if let Some(dir) = own.or_else(|| crate::file_prefs::dialog_dir(app)) {
            dialog = dialog.set_directory(dir);
        }
        let Some(path) = dialog.save_file() else {
            return;
        };
        let (send, ctx) = (app.pdfs.mail.0.clone(), ctx.clone());
        std::thread::spawn(move || {
            let saved = doc.extract(pages).and_then(|bytes| {
                crate::platform::write_copy(&path, bytes).map_err(|e| e.to_string())
            });
            let _ = send.send(Inbox::Note(match saved {
                Ok(()) => crate::said!("Saved as {}", path.display()),
                Err(e) => format!("{}: {e}", path.display()),
            }));
            ctx.request_repaint();
        });
    }
    #[cfg(target_arch = "wasm32")]
    match doc.extract(pages) {
        Ok(bytes) => crate::platform::download(&file, &bytes),
        Err(e) => app.notify(ctx, format!("{file}: {e}")),
    }
}

/// Takes in what came back from dialogs and threads.
pub fn receive(app: &mut App, ctx: &egui::Context) {
    while let Ok(mail) = app.pdfs.mail.1.try_recv() {
        let index = |app: &App, id: u64| app.tabs.iter().position(|t| t.id == id);
        match mail {
            Inbox::Note(text) => app.notify(ctx, text),
            Inbox::Pages(id, after, bytes) => {
                let Some(index) = index(app, id) else {
                    continue;
                };
                if let Err(e) = insert(app, ctx, index, after, bytes) {
                    app.notify(ctx, format!("The pages were not inserted: {e}"));
                }
            }
            Inbox::Picture(id, page, picture) => {
                let Some(index) = index(app, id) else {
                    continue;
                };
                match picture {
                    Ok(p) => place(app, ctx, index, page, p),
                    Err(e) => app.notify(ctx, format!("The picture was not inserted: {e}")),
                }
            }
        }
    }
}

/// Puts the pages of the file `bytes` after page `after`.
pub fn insert(
    app: &mut App,
    ctx: &egui::Context,
    index: usize,
    after: usize,
    bytes: Vec<u8>,
) -> Result<(), String> {
    let v = app.pdfs.views.get(&app.tabs[index].id);
    let count = v.map_or(0, View::page_count);
    // (it is read in a process of its own first)
    let theirs = super::Doc::open(bytes.clone())?.sizes.len();
    let after = after.min(count.saturating_sub(1));
    let mut pages: Vec<From> = (0..count).map(From::Here).collect();
    pages.splice(after + 1..after + 1, (0..theirs).map(From::Other));
    let new = Order {
        pages,
        other: Some((bytes, String::new())),
    };
    super::review::apply(app, ctx, index, Edit::Order(new, after + 1));
    Ok(())
}

/// Puts a picture in the middle of a page, not larger than half of it.
pub fn place(app: &mut App, ctx: &egui::Context, index: usize, page: usize, p: Picture) {
    let id = app.tabs[index].id;
    let Some(v) = app.pdfs.views.get_mut(&id) else {
        return;
    };
    let Some((w, h)) = v.doc.as_ref().ok().and_then(|d| d.sizes.get(page).copied()) else {
        return;
    };
    let own = vec2(p.size[0].max(1) as f32, p.size[1].max(1) as f32) * 0.75;
    let k = (w * 0.5 / own.x).min(h * 0.5 / own.y).min(1.0);
    let at = Rect::from_center_size(pos2(w / 2.0, h / 2.0), own * k);
    v.take_up(Tool::Change);
    v.scroll_to = Some(Target::Match(page, at));
    super::review::apply(app, ctx, index, Edit::Stamp(page, at, Box::new(p)));
}

/// After drawing on `page`: what was drawn last is chosen.
pub fn choose_last(v: &mut View, page: usize) {
    let last = v.extras.get(&page).and_then(|e| {
        let mut notes = e.notes.iter().rev();
        notes.find(|n| n.drawing.is_some()).and_then(|n| n.id)
    });
    v.edit.chosen = last.map(|id| Chosen::Drawing(page, id));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_orders() {
        let new = |a: PageAction| {
            order(&a, 5, (1.0, 2.0)).map(|(p, here)| {
                let p: Vec<i32> = p
                    .iter()
                    .map(|p| match p {
                        From::Here(i) => *i as i32,
                        _ => -1,
                    })
                    .collect();
                (p, here)
            })
        };
        assert_eq!(
            new(PageAction::Delete(vec![1, 4])),
            Some((vec![0, 2, 3], 1))
        );
        assert_eq!(
            new(PageAction::Delete(vec![4])),
            Some((vec![0, 1, 2, 3], 3))
        );
        assert_eq!(
            new(PageAction::Duplicate(vec![1, 2])),
            Some((vec![0, 1, 2, 1, 2, 3, 4], 3))
        );
        assert_eq!(
            new(PageAction::Move(vec![3, 4], 1)),
            Some((vec![0, 3, 4, 1, 2], 1))
        );
        assert_eq!(
            new(PageAction::Move(vec![0], 5)),
            Some((vec![1, 2, 3, 4, 0], 4))
        );
        // where they are already
        assert_eq!(new(PageAction::Move(vec![2], 3)), None);
        assert_eq!(new(PageAction::Move(vec![2, 3], 2)), None);
        assert_eq!(
            new(PageAction::Blank(0)),
            Some((vec![0, -1, 1, 2, 3, 4], 1))
        );
    }

    #[test]
    fn a_picture_keeps_its_shape_at_a_corner() {
        let r = Rect::from_min_size(pos2(10.0, 10.0), vec2(100.0, 50.0));
        let corner = Grip::Edge(-1, -1);
        let new = in_shape(r, resized(r, corner, vec2(-100.0, 0.0)), corner);
        assert_eq!(new.max, r.max);
        assert_eq!(new.size(), vec2(200.0, 100.0));
        let side = Grip::Edge(1, 0);
        let new = in_shape(r, resized(r, side, vec2(50.0, 9.0)), side);
        assert_eq!(new, Rect::from_min_size(r.min, vec2(150.0, 50.0)));
        // it does not turn over
        assert!(resized(r, side, vec2(-500.0, 0.0)).width() > 0.0);
    }
}
