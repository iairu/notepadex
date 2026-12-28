//! What handwriting shows: the bar of pens above the note, the sheet that
//! is drawn on in its place, and the pencil over a drawing that is not.

use super::drawing::{self, Pen, Point, Stroke as Line};
use super::{Hand, Sheet, Tool, COLORS, MARKERS, WIDTHS};
use crate::app::App;
use egui::{pos2, vec2, Color32, Pos2, Rect, Sense, Shape, Stroke, StrokeKind, Ui};

/// The height of the bar with one line of buttons, and of each more.
const HEIGHT: f32 = 30.0;
const LINE: f32 = 26.0;
const BUTTON: f32 = 26.0;
/// The distance of the lines on the sheet, and how far the eraser reaches.
const RULE: f32 = 36.0;
const ERASER: f32 = 8.0;
/// A point nearer to the last one says nothing new.
const NEAR: f32 = 0.8;

/// The strokes as shapes, made once.
#[derive(Default)]
pub struct Shapes {
    scale: f32,
    dark: bool,
    made: Vec<(Key, Option<Shape>)>,
}

/// Tells one stroke from another.
type Key = (usize, Pos2, Pos2, String);

fn key(s: &Line) -> Key {
    let at = |q: Option<&Point>| q.map_or(Pos2::ZERO, |q| q.at);
    let (first, last) = (at(s.points.first()), at(s.points.last()));
    (
        s.points.len(),
        first,
        last,
        format!("{}{}", s.color, s.width),
    )
}

fn color(s: &Line, dark: bool) -> Color32 {
    let hex = match s.color.as_str() {
        drawing::TEXT if dark => drawing::TEXT_DARK,
        c => c,
    };
    let c = Color32::from_hex(hex).unwrap_or(Color32::GRAY);
    match s.pen {
        Pen::Ink => c,
        Pen::Marker => c.gamma_multiply(drawing::MARKER),
    }
}

/// `s` drawn from the corner of the sheet, `scale` times its size.
fn shapes_of(s: &Line, scale: f32, dark: bool, complete: bool) -> Option<Shape> {
    let edge: Vec<Pos2> = s
        .outline(complete)
        .into_iter()
        .map(|q| (q.to_vec2() * scale).to_pos2())
        .collect();
    if edge.len() < 3 {
        return None;
    }
    let c = color(s, dark);
    let mut mesh = crate::diagram::filled(&edge, c);
    if s.pen == Pen::Ink {
        soften(&mut mesh, &edge, c);
    }
    Some(Shape::mesh(mesh))
}

/// A soft edge around the area inside `edge`: a band that fades out. (Not a
/// line: its corners would stick out where the stroke turns sharply.)
fn soften(mesh: &mut egui::Mesh, edge: &[Pos2], c: Color32) {
    const BAND: f32 = 0.8;
    let n = edge.len();
    let mut area = 0.0;
    for i in 0..n {
        let (a, b) = (edge[i], edge[(i + 1) % n]);
        area += a.x * b.y - b.x * a.y;
    }
    let out = if area > 0.0 { BAND } else { -BAND };
    let first = mesh.vertices.len() as u32;
    for i in 0..n {
        let (a, b) = (edge[(i + n - 1) % n], edge[(i + 1) % n]);
        let away = (b - a).normalized().rot90() * out;
        mesh.colored_vertex(edge[i], c);
        mesh.colored_vertex(edge[i] + away, Color32::TRANSPARENT);
        let (k, next) = (first + 2 * i as u32, first + 2 * ((i + 1) % n) as u32);
        mesh.add_triangle(k, k + 1, next);
        mesh.add_triangle(next, k + 1, next + 1);
    }
}

impl Shapes {
    fn paint(&mut self, p: &egui::Painter, strokes: &[Line], at: Pos2, scale: f32, dark: bool) {
        if self.scale != scale || self.dark != dark {
            self.made.clear();
            (self.scale, self.dark) = (scale, dark);
        }
        self.made.truncate(strokes.len());
        for (i, s) in strokes.iter().enumerate() {
            let k = key(s);
            if self.made.get(i).is_none_or(|m| m.0 != k) {
                let new = (k, shapes_of(s, scale, dark, true));
                match self.made.get_mut(i) {
                    Some(m) => *m = new,
                    None => self.made.push(new),
                }
            }
            p.extend(self.made[i].1.iter().map(|shape| {
                let mut shape = shape.clone();
                shape.translate(at.to_vec2());
                shape
            }));
        }
    }
}

/// The bar of pens, in place of the formatting bar while a drawing in the
/// document of tab `index` is drawn on. False when there is none.
pub fn bar(app: &mut App, ui: &mut Ui, index: usize) -> bool {
    let doc = crate::views::document_index(app, index);
    let id = app.tabs[doc].id;
    if app.ink.sheet.as_ref().is_none_or(|s| s.tab != id) {
        return false;
    }
    let t = app.theme;
    let spacing = ui.spacing().item_spacing.y;
    ui.spacing_mut().item_spacing.y = 0.0;
    // the buttons go on in the next line where there is no room for all
    let width = ui.available_width();
    let colors = match app.ink.hand.tool {
        Tool::Eraser => 0,
        Tool::Marker => MARKERS.len() + WIDTHS.len(),
        Tool::Pen => COLORS.len() + WIDTHS.len(),
    };
    let (in_line, lines) = crate::wrap_bar::grid(width - 74.0, BUTTON, 3 + colors + 2);
    let height = HEIGHT + LINE * (lines - 1) as f32;
    let (rect, _) = ui.allocate_exact_size(vec2(width, height), Sense::hover());
    ui.spacing_mut().item_spacing.y = spacing;
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 0.0, t.bg);
    painter.hline(rect.x_range(), rect.bottom(), Stroke::new(1.0, t.line));
    let dark = ui.visuals().dark_mode;
    let y = rect.top() + HEIGHT / 2.0;

    let place = Rect::from_min_size(pos2(rect.right() - 62.0, y - 11.0), vec2(56.0, 22.0));
    // (in a `Ui` of its own: the text would start right below the button)
    let done = ui
        .new_child(egui::UiBuilder::new().max_rect(place))
        .put(place, egui::Button::new("Done"))
        .on_hover_text("Keep the drawing in the note (Esc)")
        .clicked();

    let left = rect.left() + 6.0;
    let base = ui.scope_id().with(("ink_bar", index));
    let mut n = 0;
    // a painted button: whether it was clicked, and where it is
    let mut button = |ui: &mut Ui, tip: &str, on: bool, enabled: bool| -> (bool, Pos2) {
        let at = vec2(
            BUTTON * (n % in_line) as f32,
            LINE * (n / in_line) as f32 - 12.0,
        );
        let r = Rect::from_min_size(pos2(left, y) + at, vec2(BUTTON, 24.0));
        n += 1;
        let sense = if enabled {
            Sense::click()
        } else {
            Sense::hover()
        };
        let resp = ui.interact(r, base.with(n), sense);
        resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, enabled, on, tip));
        if on || (enabled && resp.hovered()) {
            painter.rect_filled(r.shrink(1.0), 4.0, t.hot_bg);
        }
        if on {
            let edge = Stroke::new(1.0, t.accent);
            painter.rect_stroke(r.shrink(1.0), 4.0, edge, StrokeKind::Inside);
        }
        (resp.on_hover_text(tip).clicked(), r.center())
    };
    let hand = &mut app.ink.hand;
    for (tool, tip) in [
        (Tool::Pen, "Pen"),
        (Tool::Marker, "Highlighter"),
        (Tool::Eraser, "Eraser: removes whole strokes"),
    ] {
        let (clicked, c) = button(ui, tip, hand.tool == tool, true);
        tool_icon(&painter, c, tool, t.text, &chosen(hand, tool, dark));
        if clicked {
            hand.tool = tool;
        }
    }
    // (not where a line begins)
    let gap = |c: Pos2| {
        let (x, y) = (c.x - BUTTON / 2.0, c.y);
        if x < left + 1.0 {
            return;
        }
        let at = x.round() + 0.5;
        painter.vline(at, y - 8.0..=y + 8.0, Stroke::new(1.0, t.line));
    };
    let mut gaps = Vec::new();
    if hand.tool != Tool::Eraser {
        let marker = hand.tool == Tool::Marker;
        let colors = if marker { MARKERS } else { COLORS };
        for (i, (hex, name)) in colors.into_iter().enumerate() {
            let now = if marker { hand.marker } else { hand.color };
            let (clicked, c) = button(ui, name, now == i, true);
            if i == 0 {
                gaps.push(c);
            }
            let hex = if hex == drawing::TEXT && dark {
                drawing::TEXT_DARK
            } else {
                hex
            };
            let c32 = Color32::from_hex(hex).unwrap_or(Color32::GRAY);
            painter.circle_filled(c, 6.5, c32);
            if clicked {
                *(if marker {
                    &mut hand.marker
                } else {
                    &mut hand.color
                }) = i;
            }
        }
        for (i, (_, _, name)) in WIDTHS.into_iter().enumerate() {
            let (clicked, c) = button(ui, name, hand.width == i, true);
            if i == 0 {
                gaps.push(c);
            }
            painter.circle_filled(c, 1.6 + i as f32 * 1.5, t.text);
            if clicked {
                hand.width = i;
            }
        }
    }
    if let Some(s) = &mut app.ink.sheet {
        for (back, tip, can) in [
            (true, "Undo (Ctrl+Z)", s.can_undo()),
            (false, "Redo (Ctrl+Y)", s.can_redo()),
        ] {
            let (clicked, c) = button(ui, &crate::shortcuts::shown(tip), false, can);
            if back {
                gaps.push(c);
            }
            let ink = if can { t.text } else { t.disabled_text };
            turn_icon(&painter, c, back, ink);
            if clicked {
                s.step(back);
            }
        }
    }
    for g in gaps {
        gap(g);
    }
    if done {
        let ctx = ui.ctx().clone();
        super::finish(app, &ctx);
    }
    true
}

/// The colour a tool draws in.
fn chosen(hand: &Hand, tool: Tool, dark: bool) -> Color32 {
    let hand = Hand { tool, ..*hand };
    let line = hand.stroke();
    line.map_or(Color32::TRANSPARENT, |s| color(&s, dark).to_opaque())
}

fn tool_icon(p: &egui::Painter, c: Pos2, tool: Tool, fg: Color32, ink: &Color32) {
    let thin = Stroke::new(1.2, fg);
    match tool {
        Tool::Pen | Tool::Marker => {
            // a pen that points down to the left
            let w = if tool == Tool::Pen { 2.2 } else { 3.6 };
            let along = vec2(1.0, -1.0).normalized();
            let side = along.rot90() * w;
            let tip = c + vec2(-6.0, 5.0);
            let neck = tip + along * 4.5;
            let end = tip + along * 15.0;
            let body = vec![neck + side, end + side, end - side, neck - side];
            p.add(Shape::convex_polygon(
                vec![tip, neck + side, neck - side],
                *ink,
                Stroke::new(0.8, fg),
            ));
            p.add(Shape::closed_line(body, thin));
        }
        Tool::Eraser => {
            let along = vec2(1.0, -1.0).normalized();
            let side = along.rot90() * 3.8;
            let at = |k: f32| c + along * k;
            let corners = vec![
                at(-6.5) + side,
                at(6.5) + side,
                at(6.5) - side,
                at(-6.5) - side,
            ];
            p.add(Shape::closed_line(corners, thin));
            p.line_segment([at(-1.5) + side, at(-1.5) - side], thin);
        }
    }
}

fn turn_icon(p: &egui::Painter, c: Pos2, back: bool, fg: Color32) {
    let flip = if back { 1.0 } else { -1.0 };
    let line = Stroke::new(1.4, fg);
    let at = |x: f32, y: f32| c + vec2(x * flip, y);
    let arc: Vec<Pos2> = (0..=10)
        .map(|k| {
            let a = (k as f32 / 10.0 - 0.5) * std::f32::consts::PI;
            at(1.0 + 4.5 * a.cos(), 0.5 + 4.0 * a.sin())
        })
        .collect();
    p.line(arc, line);
    p.line_segment([at(-5.0, -3.5), at(1.0, -3.5)], line);
    p.line_segment([at(1.0, 4.5), at(-3.0, 4.5)], line);
    p.line(vec![at(-2.5, -6.2), at(-5.2, -3.5), at(-2.5, -0.8)], line);
}

/// The sheet that is drawn on, at `rect` of the window; `clip` is what of
/// the note can be seen.
fn sheet(app: &mut App, ui: &mut Ui, index: usize, rect: Rect, clip: Rect) {
    let t = app.theme;
    let dark = ui.visuals().dark_mode;
    let hand = app.ink.hand;
    let Some(s) = &mut app.ink.sheet else { return };
    let scale = (rect.width() / s.drawing.size.x.max(1.0)).max(0.01);
    let seen = rect.intersect(clip);
    if !seen.is_positive() {
        return;
    }
    let id = ui.scope_id().with(("ink_sheet", index));
    let resp = ui.interact(seen, id, Sense::click_and_drag());
    resp.widget_info(|| {
        egui::WidgetInfo::labeled(egui::Role::Image, true, "Handwriting: draw here")
    });
    draw(s, ui, &resp, &hand, rect, scale);

    let p = ui.painter_at(clip);
    p.rect_filled(rect, 4.0, t.text.gamma_multiply(0.035));
    let rule = Stroke::new(1.0, t.text.gamma_multiply(0.09));
    let mut y = rect.top() + RULE * scale;
    while y < rect.bottom() - 4.0 {
        p.hline(rect.x_range(), y.round() + 0.5, rule);
        y += RULE * scale;
    }
    p.rect_stroke(rect, 4.0, Stroke::new(1.0, t.accent), StrokeKind::Inside);
    let now = |pen: Pen| {
        let Some(now) = s.now.as_ref().filter(|n| n.pen == pen) else {
            return;
        };
        if let Some(mut shape) = shapes_of(now, scale, dark, false) {
            shape.translate(rect.min.to_vec2());
            p.add(shape);
        }
    };
    // the marker goes below the ink
    now(Pen::Marker);
    s.shapes
        .paint(&p, &s.drawing.strokes, rect.min, scale, dark);
    now(Pen::Ink);
    if let Some(at) = resp.hover_pos() {
        if hand.tool == Tool::Eraser {
            ui.ctx().set_cursor_icon(egui::CursorIcon::None);
            p.circle_stroke(at, ERASER * scale, Stroke::new(1.2, t.text));
        } else {
            ui.ctx().set_cursor_icon(egui::CursorIcon::Crosshair);
        }
    }
}

/// What the pen did since the last frame: every point of it, not only the
/// last, so that quick writing stays round.
fn draw(s: &mut Sheet, ui: &Ui, resp: &egui::Response, hand: &Hand, rect: Rect, scale: f32) {
    use egui::{Event, PointerButton::Primary};
    let ours = resp.contains_pointer() || resp.is_pointer_button_down_on() || resp.clicked();
    let events = ui.input(|i| i.events.clone());
    let size = s.drawing.size;
    let on_sheet = |q: Pos2| {
        let q = (q - rect.min) / scale;
        pos2(q.x.clamp(0.0, size.x), q.y.clamp(0.0, size.y))
    };
    let mut force = s.now.as_ref().and_then(|n| n.points.last()?.force);
    for e in &events {
        match e {
            // a finger and a mouse do not say, or always the same
            Event::Touch { force: f, .. } => force = f.filter(|f| *f > 0.0 && *f < 1.0),
            Event::PointerButton {
                pos,
                button: Primary,
                pressed: true,
                ..
            } if ours && resp.rect.contains(*pos) => {
                let at = on_sheet(*pos);
                s.last = Some(at);
                s.erased = false;
                s.now = hand.stroke();
                match &mut s.now {
                    Some(now) => now.points.push(Point { at, force }),
                    None => erase(s, at),
                }
            }
            Event::PointerMoved(pos) if s.last.is_some() => {
                let at = on_sheet(*pos);
                match &mut s.now {
                    Some(now) => {
                        if now.points.last().is_none_or(|l| l.at.distance(at) >= NEAR) {
                            now.points.push(Point { at, force });
                        }
                    }
                    None => erase(s, at),
                }
                s.last = Some(at);
            }
            Event::PointerButton {
                button: Primary,
                pressed: false,
                ..
            } => lift(s),
            _ => {}
        }
    }
    // the button was let go outside of the window
    if s.last.is_some() && !ui.input(|i| i.pointer.primary_down()) {
        lift(s);
    }
}

fn lift(s: &mut Sheet) {
    s.last = None;
    if let Some(now) = s.now.take() {
        s.add(now);
        s.grow();
    }
}

/// The eraser moved to `at`: the strokes on its way go.
fn erase(s: &mut Sheet, at: Pos2) {
    let from = s.last.unwrap_or(at);
    let hit = |l: &Line| l.touched(from, at, ERASER);
    if !s.drawing.strokes.iter().any(hit) {
        return;
    }
    // all that one move takes away comes back at once
    if !std::mem::replace(&mut s.erased, true) {
        s.change();
    }
    s.drawing.strokes.retain(|l| !hit(l));
    s.dirty = true;
}

/// Over the note of tab `index`, once it is drawn: the sheet, and a pencil
/// on the drawing the pointer is over.
pub fn overlay(app: &mut App, ui: &mut Ui, index: usize) {
    let doc = crate::views::document_index(app, index);
    let id = app.tabs[doc].id;
    let Some(live) = &app.tabs[index].view.live_md else {
        return;
    };
    let Some(clip) = live.clip else { return };
    let sheet_src = app.ink.sheet.as_ref().filter(|s| s.tab == id);
    let sheet_src = sheet_src.map(|s| s.src.clone());
    let base = &live.base;
    let mut on = None;
    let mut others = Vec::new();
    for s in live.spots.iter() {
        if on.is_none() && sheet_src.as_ref() == Some(&s.src) {
            on = Some(s.rect);
        } else if crate::md_images::is_drawing(ui.ctx(), &crate::md_images::resolve(&s.src, base)) {
            others.push((s.src.clone(), s.rect));
        }
    }
    if let Some(rect) = on {
        sheet(app, ui, index, rect, clip);
    }
    let writable = !app.tabs[doc].view.read_only && !app.tabs[index].view.read_only;
    let pointer = ui.input(|i| i.pointer.hover_pos());
    for (n, (src, rect)) in others.into_iter().enumerate() {
        let seen = rect.intersect(clip);
        if !writable || !seen.is_positive() || !pointer.is_some_and(|p| seen.contains(p)) {
            continue;
        }
        let r = Rect::from_min_size(seen.right_top() + vec2(-32.0, 4.0), vec2(28.0, 24.0));
        let id = ui.scope_id().with(("ink_edit", index, n));
        let resp = ui.interact(r, id, Sense::click());
        crate::a11y::button(&resp, "Draw on this handwriting");
        let t = app.theme;
        let p = ui.painter_at(clip);
        p.rect_filled(r, 4.0, if resp.hovered() { t.hot_bg } else { t.soft_bg });
        p.rect_stroke(r, 4.0, Stroke::new(1.0, t.edge), StrokeKind::Inside);
        tool_icon(&p, r.center() + vec2(-1.0, 1.0), Tool::Pen, t.text, &t.text);
        let twice = ui.input(|i| {
            i.pointer
                .button_double_clicked(egui::PointerButton::Primary)
        });
        let twice = twice && ui.rect_contains_pointer(seen);
        if resp.on_hover_text("Go on with this handwriting").clicked() || twice {
            super::open(app, app.tabs[doc].id, &src);
        }
    }
}
