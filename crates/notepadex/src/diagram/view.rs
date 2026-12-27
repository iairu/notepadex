//! The diagram in its tab: the toolbar, the pointer and the keys.

use super::shelf::Make;
use super::*;
use crate::scroll_menu::UiExt as _;
use crate::theme::Theme;
use crate::tint::Tint;
use egui::{pos2, vec2, Color32, Key, Modifiers, Painter, Pos2, Rect, Sense, Stroke, Ui, Vec2};
use nex_diagram::geom::{r, Align, Fill, Path};
use nex_diagram::model::{End, New, Shape, Value};

/// How near (in screen points) the pointer takes hold of something.
const REACH: f32 = 8.0;
/// How far outside a shape the dots are that connectors are drawn from.
const OUT: f32 = 20.0;

const EDGES: [Edge; 8] = [
    (-1, -1),
    (0, -1),
    (1, -1),
    (1, 0),
    (1, 1),
    (0, 1),
    (-1, 1),
    (-1, 0),
];

/// Draws tab `index`'s diagram in place of its editor.
pub fn show(app: &mut App, ui: &mut Ui, index: usize) {
    let Some(drawio) = kind(app, index) else {
        return;
    };
    crate::umlet::paint::fonts::look_up(ui.ctx());
    if !std::mem::replace(&mut app.diagram.hand, true) {
        // the handwriting is there from the next frame on
        ui.ctx().request_repaint();
    }
    app.diagram.side.load();
    let tab_id = app.tabs[index].id;
    let mut view = app
        .diagram
        .views
        .remove(&tab_id)
        .filter(|v| v.drawio == drawio)
        .unwrap_or_else(|| View::new(drawio));
    let mut side = std::mem::take(&mut app.diagram.side);
    sync(app, index, &mut view);
    pictures(&app.diagram.loader, ui.ctx(), &mut view);
    let fonts = app.diagram.fonts(app.umlet.faces.as_ref()).0;
    let mut after = Vec::new();
    draw(app, ui, index, &mut view, &mut side, &fonts, &mut after);
    // while the pointer is down the change is not over
    let busy = view.drag.is_some() || ui.input(|i| i.pointer.any_down());
    if !busy && view.typing.is_none() && view.clicks.is_none() {
        commit(app, ui.ctx(), index, &mut view);
    }
    app.diagram.views.insert(tab_id, view);
    app.diagram.side = side;
    if !after.is_empty() && index != app.active {
        app.activate(index);
    }
    app.pending_commands.append(&mut after);
}

fn tools(drawio: bool) -> Vec<(Tool, &'static str, &'static [Key])> {
    let shape = |s: &str| Tool::Shape(s.into());
    let line = |s: &str| Tool::Line(s.into());
    let mut all: Vec<(Tool, &str, &'static [Key])> = vec![
        (Tool::Hand, "Move Around (H, or hold Space)", &[Key::H]),
        (Tool::Select, "Select (V or 1)", &[Key::V, Key::Num1]),
        (
            shape("rectangle"),
            "Rectangle (R or 2)",
            &[Key::R, Key::Num2],
        ),
        (shape("diamond"), "Diamond (D or 3)", &[Key::D, Key::Num3]),
        (shape("ellipse"), "Ellipse (O or 4)", &[Key::O, Key::Num4]),
        (line("arrow"), "Arrow (A or 5)", &[Key::A, Key::Num5]),
        (line("line"), "Line (L or 6)", &[Key::L, Key::Num6]),
        (Tool::Pen, "Draw (P or 7)", &[Key::P, Key::Num7]),
        (Tool::Text, "Text (T or 8)", &[Key::T, Key::Num8]),
        (Tool::Eraser, "Eraser (E or 0)", &[Key::E, Key::Num0]),
    ];
    let frame = if drawio { "Container (F)" } else { "Frame (F)" };
    all.push((shape("frame"), frame, &[Key::F]));
    all
}

/// Asks for the pictures the diagram links to on the web, and hands over
/// those that came.
fn pictures(loader: &crate::md_images::Loader, ctx: &egui::Context, view: &mut View) {
    let Ok(doc) = &mut view.doc else {
        return;
    };
    let m = doc.edit();
    for url in m.wanted() {
        if !view.awaited.contains(&url) {
            view.awaited.push(url);
        }
    }
    view.awaited.retain(|url| match loader.bytes_of(ctx, url) {
        None => true,
        Some(got) => {
            if let Some(data) = got.ok().filter(|d| excalidraw::is_picture(d)) {
                m.supply(url, Arc::new(data));
            }
            false
        }
    });
}

/// What the pointer can take hold of on what is selected.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Grip {
    Edge(Edge),
    Turn,
    /// A point of the line.
    Point(usize),
    /// The middle of a part of the line, before point `k`: a new point.
    Between(usize),
    /// The middle of a straight part between corners, which moves.
    Part(usize),
    /// Where a connector is drawn from: out of this side.
    Out(Edge),
}

/// How a line can be bent.
#[derive(Clone, Copy, PartialEq)]
enum Bend {
    Free,
    Parts,
    Ends,
}

fn bend(view: &View) -> Bend {
    let word = |key: &str| {
        let p = view.props.iter().flatten().find(|p| p.key == key)?;
        match &p.value {
            Some(Value::Text(t)) => Some(t.as_str()),
            _ => None,
        }
    };
    match (word("route"), word("arrow")) {
        (Some("orthogonal" | "horizontal" | "vertical"), _) | (_, Some("elbow")) => Bend::Parts,
        (Some("entity"), _) => Bend::Ends,
        _ => Bend::Free,
    }
}

/// The grips of what is selected, on the screen.
fn grips(view: &View) -> Vec<(Grip, Pos2)> {
    let at = view.at();
    let Some(m) = view.model() else {
        return Vec::new();
    };
    let one = match &view.selected[..] {
        [] => return Vec::new(),
        [id] => m.shape(id),
        _ => None,
    };
    if let Some(s) = one.filter(|s| s.kind == Kind::Line) {
        let n = s.points.len();
        let bend = bend(view);
        let mut out: Vec<(Grip, Pos2)> = Vec::new();
        for (k, q) in s.points.iter().enumerate() {
            if bend == Bend::Free || k == 0 || k + 1 == n {
                out.push((Grip::Point(k), at.pos(*q)));
            }
        }
        for k in 1..n {
            let (a, b) = (at.pos(s.points[k - 1]), at.pos(s.points[k]));
            if a.distance(b) < REACH * 4.0 {
                continue;
            }
            let c = a + (b - a) / 2.0;
            match bend {
                Bend::Free => out.push((Grip::Between(k), c)),
                Bend::Parts => out.push((Grip::Part(k), c)),
                Bend::Ends => {}
            }
        }
        return out;
    }
    let (b, angle) = match one {
        Some(s) => (s.rect, s.angle),
        None => match view.frame() {
            Some(b) => (b, 0.0),
            None => return Vec::new(),
        },
    };
    let c = at.pos(b.center());
    let half = at.rect(&b).size() / 2.0;
    let turn = egui::emath::Rot2::from_angle(angle as f32);
    let spot = |x: f32, y: f32, more: f32| {
        c + turn * (vec2(half.x * x, half.y * y) + vec2(more * x, more * y))
    };
    let mut out = Vec::new();
    if one.is_none_or(|s| s.rotatable) {
        let v = vec2(half.x + 14.0, -half.y - 14.0);
        out.push((Grip::Turn, c + turn * v));
    }
    if one.is_none_or(|s| s.resizable) {
        for (x, y) in EDGES {
            // no room for the middle ones
            if x == 0 && half.x < 14.0 || y == 0 && half.y < 14.0 {
                continue;
            }
            out.push((Grip::Edge((x, y)), spot(x.into(), y.into(), 3.0)));
        }
    }
    if one.is_some_and(|s| s.connectable) {
        for (x, y) in EDGES.into_iter().filter(|(x, y)| *x == 0 || *y == 0) {
            out.push((Grip::Out((x, y)), spot(x.into(), y.into(), OUT)));
        }
    }
    out
}

/// The grip at screen point `s`: a side is one as a whole.
fn grip_at(view: &View, grips: &[(Grip, Pos2)], s: Pos2) -> Option<Grip> {
    let near = grips
        .iter()
        .map(|(g, q)| (*g, q.distance(s)))
        .filter(|(_, d)| *d <= REACH)
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(g, _)| g);
    if near.is_some() || !grips.iter().any(|g| matches!(g.0, Grip::Edge(_))) {
        return near;
    }
    let one = match &view.selected[..] {
        [id] => view.model()?.shape(id),
        _ => None,
    };
    let (b, angle) = match one {
        Some(s) => (s.rect, s.angle),
        None => (view.frame()?, 0.0),
    };
    let area = view.at().rect(&b).expand(3.0);
    let back = egui::emath::Rot2::from_angle(-angle as f32);
    let s = area.center() + back * (s - area.center());
    let on = |a: f32, b: f32| (a - b).abs() <= 3.0;
    if !area.expand(3.0).contains(s) || area.width() < 12.0 || area.height() < 12.0 {
        None
    } else if on(s.x, area.left()) {
        Some(Grip::Edge((-1, 0)))
    } else if on(s.x, area.right()) {
        Some(Grip::Edge((1, 0)))
    } else if on(s.y, area.top()) {
        Some(Grip::Edge((0, -1)))
    } else if on(s.y, area.bottom()) {
        Some(Grip::Edge((0, 1)))
    } else {
        None
    }
}

/// The shape under screen point `s`, itself (not what a click selects).
fn under(view: &View, s: Pos2) -> Option<Id> {
    let q = view.at().back(s);
    let slack = f64::from(REACH * 0.75 / view.zoom);
    let shapes = view.model()?.shapes();
    let hit = shapes.iter().rev().find(|s| !s.locked && s.hit(q, slack));
    hit.map(|s| s.id.clone())
}

/// What a click on `raw` selects.
fn picked(view: &View, raw: &Id) -> Vec<Id> {
    let Some(m) = view.model() else {
        return Vec::new();
    };
    let owner = m.owner(raw);
    if let [one] = &view.selected[..] {
        // taken out of its group by a double-click
        if one == raw || *one == owner {
            return vec![one.clone()];
        }
    }
    m.group_of(&owner)
}

/// Selects what was clicked, with its group.
fn click(view: &mut View, hit: Option<Id>, more: bool, menu: bool) {
    match hit {
        Some(raw) => {
            let ids = picked(view, &raw);
            let on = ids.iter().any(|i| view.selected.contains(i));
            if menu && on {
                // the menu of a selection leaves it as it is
            } else if !more {
                view.select(ids);
            } else {
                let mut now = view.selected.clone();
                if on {
                    now.retain(|i| !ids.contains(i));
                } else {
                    now.extend(ids);
                }
                view.select(now);
            }
        }
        None if more => {}
        None => view.select(Vec::new()),
    }
}

/// A snapped point: on the grid, if there is one.
fn snap(view: &View, q: P, off: bool) -> P {
    let g = view.model().map_or(0.0, |m| m.grid());
    if g > 0.0 && !off {
        p((q.x / g).round() * g, (q.y / g).round() * g)
    } else {
        q
    }
}

/// `to` in one of 24 directions from `from`.
fn steer(from: P, to: P) -> P {
    let d = to - from;
    let step = std::f64::consts::PI / 12.0;
    let a = (d.y.atan2(d.x) / step).round() * step;
    let long = d.x * a.cos() + d.y * a.sin();
    from + p(a.cos() * long, a.sin() * long)
}

fn start_state(m: &dyn Model, ids: &[Id]) -> Vec<Shape> {
    ids.iter().filter_map(|id| m.shape(id).cloned()).collect()
}

#[derive(Clone, Copy, Default)]
struct Mods {
    shift: bool,
    ctrl: bool,
    alt: bool,
}

/// What a drag that starts at `origin` does.
fn take_hold(view: &mut View, origin: Pos2, mods: Mods, can_edit: bool) -> Option<Drag> {
    let from = view.at().back(origin);
    if !can_edit {
        let lasso = view.tool == Tool::Select && under(view, origin).is_none();
        return Some(if lasso && (mods.shift || mods.ctrl) {
            Drag::Lasso {
                from,
                to: from,
                keep: Vec::new(),
            }
        } else {
            Drag::Pan
        });
    }
    match view.tool.clone() {
        Tool::Hand => return Some(Drag::Pan),
        Tool::Pen => {
            view.select(Vec::new());
            return Some(Drag::Pen {
                points: vec![from],
                pressures: Vec::new(),
            });
        }
        Tool::Eraser => {
            return Some(Drag::Erase {
                ids: Vec::new(),
                last: from,
            })
        }
        Tool::Text => return Some(Drag::Pan),
        Tool::Shape(kind) => {
            let from = snap(view, from, mods.alt);
            let new = New::Shape(kind, r(from.x, from.y, 1.0, 1.0));
            let id = view.edit()?.add(new)?;
            view.select(vec![id.clone()]);
            return Some(Drag::Shape { id, from });
        }
        Tool::Line(kind) => {
            return begin_line(view, &kind, from, None, mods);
        }
        Tool::Select => {}
    }
    if let Some(g) = grip_at(view, &grips(view), origin) {
        return grab(view, g, from, mods);
    }
    let raw = under(view, origin);
    let inside = view.frame().is_some_and(|f| f.contains(from))
        && !matches!(&view.selected[..], [id] if view
            .model()
            .and_then(|m| m.shape(id))
            .is_some_and(|s| s.kind != Kind::Box));
    match raw {
        Some(raw) => {
            let ids = picked(view, &raw);
            if !ids.iter().all(|i| view.selected.contains(i)) {
                click(view, Some(raw), mods.shift, false);
            }
        }
        // inside a hollow shape that is selected
        None if inside && !mods.shift => {}
        None => {
            let keep = if mods.shift {
                view.selected.clone()
            } else {
                Vec::new()
            };
            view.select(keep.clone());
            return Some(Drag::Lasso {
                from,
                to: from,
                keep,
            });
        }
    }
    let frame = view.frame()?;
    if mods.alt {
        // a copy is dragged away
        let ids = view.selected.clone();
        let m = view.edit()?;
        let what = m.copy(&ids);
        let new = m.paste(&what, Some(frame.center()))?;
        view.select(new);
    }
    Some(Drag::Move {
        ids: view.selected.clone(),
        from,
        by: p(0.0, 0.0),
        frame,
    })
}

/// Begins a connector at `from`, out of `start` or of what is there.
fn begin_line(view: &mut View, kind: &str, from: P, start: Option<Id>, mods: Mods) -> Option<Drag> {
    let zoom = f64::from(view.zoom);
    let ties = view.drawio || kind != "line";
    let m = view.model()?;
    let start = start.or_else(|| m.target(from, zoom, "").filter(|_| ties && !mods.ctrl));
    let from = if start.is_some() {
        from
    } else {
        snap(view, from, mods.alt)
    };
    let m = view.edit()?;
    let id = m.add(New::Line(kind.to_string(), vec![from, from + p(0.1, 0.1)]))?;
    if let Some(s) = &start {
        m.attach(&id, End::Start, Some((s, from)));
    }
    view.select(vec![id.clone()]);
    Some(Drag::Line {
        id,
        from,
        start,
        over: None,
    })
}

/// Takes hold of a grip.
fn grab(view: &mut View, grip: Grip, from: P, mods: Mods) -> Option<Drag> {
    let ids = view.selected.clone();
    let frame = view.frame()?;
    let m = view.model()?;
    let one = match &ids[..] {
        [id] => m.shape(id).cloned(),
        _ => None,
    };
    match grip {
        Grip::Edge(edge) => {
            let angle = one.as_ref().map_or(0.0, |s| s.angle);
            let frame = one.as_ref().map_or(frame, |s| s.rect);
            Some(Drag::Resize {
                edge,
                ids: start_state(m, &ids),
                frame,
                angle,
                from,
            })
        }
        Grip::Turn => {
            let center = frame.center();
            let d = from - center;
            Some(Drag::Turn {
                ids: start_state(m, &ids),
                center,
                from: d.y.atan2(d.x),
            })
        }
        Grip::Out((x, y)) => {
            let s = one?;
            let c = s.rect.center();
            let side = p(
                c.x + s.rect.w / 2.0 * f64::from(x),
                c.y + s.rect.h / 2.0 * f64::from(y),
            );
            let side = side.rotate(c, s.angle);
            begin_line(view, "arrow", side, Some(s.id), mods)
        }
        Grip::Point(k) => {
            let s = one?;
            Some(Drag::Point {
                id: s.id,
                k,
                points: s.points,
                over: None,
            })
        }
        Grip::Between(k) => {
            let s = one?;
            let mut points = s.points;
            let c = points[k - 1].lerp(points[k], 0.5);
            points.insert(k, c);
            Some(Drag::Point {
                id: s.id,
                k,
                points,
                over: None,
            })
        }
        Grip::Part(k) => {
            let s = one?;
            let part = m.hold_part(&s.id, k)?;
            let d = part.points[part.k] - part.points[part.k - 1];
            Some(Drag::Part {
                part,
                level: d.x.abs() > d.y.abs(),
                id: s.id,
                moved: false,
            })
        }
    }
}

/// A box dragged by `edge` from `b` by `d` (along its own sides).
fn resized(b: &R, edge: Edge, d: P, mods: Mods) -> R {
    let (x, y) = (f64::from(edge.0), f64::from(edge.1));
    let both = if mods.alt { 2.0 } else { 1.0 };
    let mut w = (b.w + d.x * x * both).max(1.0);
    let mut h = (b.h + d.y * y * both).max(1.0);
    if mods.shift && b.w > 0.0 && b.h > 0.0 {
        let k = match edge {
            (0, _) => h / b.h,
            (_, 0) => w / b.w,
            _ => (w / b.w).max(h / b.h),
        };
        (w, h) = (b.w * k, b.h * k);
    }
    // the other side stays where it is
    let place = |at: f64, was: f64, new: f64, side: f64| {
        if mods.alt {
            at + (was - new) / 2.0
        } else if side < 0.0 {
            at + was - new
        } else if side == 0.0 {
            at + (was - new) / 2.0
        } else {
            at
        }
    };
    r(place(b.x, b.w, w, x), place(b.y, b.h, h, y), w, h)
}

/// The pointer is at `now`.
fn drag(view: &mut View, now: Option<P>, delta: Vec2, pressure: Option<f32>, mods: Mods) {
    let Some(mut held) = view.drag.take() else {
        return;
    };
    view.guides.clear();
    let zoom = f64::from(view.zoom);
    match (&mut held, now) {
        (Drag::Pan, _) => view.pan += delta,
        (
            Drag::Move {
                ids,
                from,
                by,
                frame,
            },
            Some(now),
        ) => {
            let mut to = now - *from;
            if mods.shift {
                // straight across or down
                if to.x.abs() > to.y.abs() {
                    to.y = 0.0;
                } else {
                    to.x = 0.0;
                }
            }
            let guided = if view.drawio { !mods.ctrl } else { mods.ctrl };
            let mut fixed = (false, false);
            if guided {
                let (d, on) = guide(view, ids, frame.shift(to));
                to = to + d;
                fixed = on;
            }
            let on_grid = snap(view, frame.min() + to, mods.ctrl) - frame.min();
            if !fixed.0 && to.x != 0.0 {
                to.x = on_grid.x;
            }
            if !fixed.1 && to.y != 0.0 {
                to.y = on_grid.y;
            }
            let step = to - *by;
            if !step.is_zero() {
                if let Some(m) = view.edit() {
                    m.translate(ids, step);
                }
                *by = to;
            }
        }
        (
            Drag::Resize {
                edge,
                ids,
                frame,
                angle,
                from,
            },
            Some(now),
        ) => {
            let mut to = now;
            if *angle == 0.0 {
                // the dragged side goes to the grid
                let grip = p(
                    if edge.0 < 0 { frame.x } else { frame.right() },
                    if edge.1 < 0 { frame.y } else { frame.bottom() },
                );
                to = snap(view, grip + (now - *from), mods.ctrl) - grip + *from;
            }
            let zero = p(0.0, 0.0);
            let d = (to - *from).rotate(zero, -*angle);
            let new = resized(frame, *edge, d, mods);
            let corner = edge.0 != 0 && edge.1 != 0;
            let (angle, ids, frame) = (*angle, &*ids, *frame);
            if let Some(m) = view.edit() {
                if let [s] = &ids[..] {
                    // turned around another middle now
                    let c = new.center().rotate(frame.center(), angle);
                    let new = r(c.x - new.w / 2.0, c.y - new.h / 2.0, new.w, new.h);
                    m.set_rect(&s.id, new, corner);
                } else {
                    let k = p(new.w / frame.w.max(1e-6), new.h / frame.h.max(1e-6));
                    let map =
                        |q: P| p(new.x + (q.x - frame.x) * k.x, new.y + (q.y - frame.y) * k.y);
                    for s in ids {
                        if s.kind == Kind::Line {
                            m.set_points(&s.id, s.points.iter().map(|q| map(*q)).collect());
                        } else {
                            let to = R::of(map(s.rect.min()), map(s.rect.max()));
                            m.set_rect(&s.id, to, corner);
                        }
                    }
                }
            }
        }
        (Drag::Turn { ids, center, from }, Some(now)) => {
            let d = now - *center;
            let mut by = d.y.atan2(d.x) - *from;
            let step = std::f64::consts::PI / 12.0;
            if let [s] = &ids[..] {
                if mods.shift {
                    by = ((s.angle + by) / step).round() * step - s.angle;
                }
            } else if mods.shift {
                by = (by / step).round() * step;
            }
            let (ids, center) = (&*ids, *center);
            if let Some(m) = view.edit() {
                for s in ids {
                    if s.kind == Kind::Line && !s.rotatable {
                        let points = s.points.iter().map(|q| q.rotate(center, by));
                        m.set_points(&s.id, points.collect());
                        continue;
                    }
                    let to = s.rect.center().rotate(center, by);
                    if let Some(now) = m.shape(&s.id).map(|s| s.rect.center()) {
                        m.translate(std::slice::from_ref(&s.id), to - now);
                    }
                    m.set_angle(&s.id, s.angle + by);
                }
            }
        }
        (
            Drag::Point {
                id,
                k,
                points,
                over,
            },
            Some(now),
        ) => {
            let (k, n) = (*k, points.len());
            let end = match k {
                0 => Some(End::Start),
                k if k + 1 == n => Some(End::Finish),
                _ => None,
            };
            *over = end
                .filter(|_| !mods.ctrl)
                .and_then(|_| view.model()?.target(now, zoom, id));
            points[k] = if mods.shift && n > 1 {
                steer(points[if k == 0 { 1 } else { k - 1 }], now)
            } else if over.is_some() {
                now
            } else {
                snap(view, now, mods.ctrl)
            };
            let (id, over, points) = (id.clone(), over.clone(), points.clone());
            if let Some(m) = view.edit() {
                if let Some(end) = end {
                    m.attach(&id, end, None);
                }
                m.set_points(&id, points);
                if let (Some(end), Some(o)) = (end, &over) {
                    m.attach(&id, end, Some((o, now)));
                }
            }
        }
        (
            Drag::Part {
                id,
                part,
                level,
                moved,
            },
            Some(now),
        ) => {
            let q = snap(view, now, mods.ctrl);
            for i in [part.k - 1, part.k] {
                if *level {
                    part.points[i].y = q.y;
                } else {
                    part.points[i].x = q.x;
                }
            }
            *moved = true;
            if let Some(m) = view.edit() {
                m.set_part(id, part);
            }
        }
        (Drag::Shape { id, from }, Some(now)) => {
            let mut to = snap(view, now, mods.alt);
            if mods.shift {
                let d = to - *from;
                let long = d.x.abs().max(d.y.abs());
                to = *from + p(long.copysign(d.x), long.copysign(d.y));
            }
            let b = R::of(*from, to);
            let id = id.clone();
            if let Some(m) = view.edit() {
                m.set_rect(&id, r(b.x, b.y, b.w.max(1.0), b.h.max(1.0)), false);
            }
        }
        (
            Drag::Line {
                id,
                from,
                start,
                over,
            },
            Some(now),
        ) => {
            *over = pull(view, id, &[*from], start.as_ref(), now, mods);
        }
        (Drag::Pen { points, pressures }, Some(now)) => {
            let far = points.last().is_none_or(|l| l.dist(now) * zoom > 1.0);
            if far {
                if let Some(f) = pressure.filter(|_| pressures.len() == points.len() - 1) {
                    pressures.push(f64::from(f));
                }
                points.push(now);
            }
        }
        (Drag::Lasso { from, to, keep }, Some(now)) => {
            *to = now;
            let b = R::of(*from, now);
            let mut ids = keep.clone();
            if let Some(m) = view.model() {
                for s in m.shapes() {
                    if !s.locked && b.holds(&s.frame()) && m.owner(&s.id) == s.id {
                        ids.extend(m.group_of(&s.id));
                    }
                }
            }
            if ids.len() != view.selected.len() || ids.iter().any(|i| !view.selected.contains(i)) {
                view.select(ids);
            }
        }
        (Drag::Erase { ids, last }, Some(now)) => {
            let steps = (last.dist(now) * zoom / 5.0).ceil().clamp(1.0, 60.0);
            for k in 0..=steps as usize {
                let q = view.at().pos(last.lerp(now, k as f64 / steps));
                if let Some(raw) = under(view, q) {
                    erase(view, &raw, ids);
                }
            }
            *last = now;
        }
        _ => {}
    }
    view.drag = Some(held);
}

/// Adds what a click on `raw` selects to what is erased.
fn erase(view: &View, raw: &Id, ids: &mut Vec<Id>) {
    let Some(m) = view.model() else {
        return;
    };
    for id in m.group_of(&m.owner(raw)) {
        if !ids.contains(&id) {
            ids.push(id);
        }
    }
}

/// Moves the loose end of the new line `id` to `now`. Returns the shape it
/// holds on to there.
fn pull(
    view: &mut View,
    id: &Id,
    before: &[P],
    start: Option<&Id>,
    now: P,
    mods: Mods,
) -> Option<Id> {
    let zoom = f64::from(view.zoom);
    let m = view.model()?;
    let line = m.shape(id)?;
    // (an Excalidraw line is no connector)
    let ties = view.drawio || line.kind == Kind::Line && view.tool != Tool::Line("line".into());
    let over = m.target(now, zoom, id).filter(|_| ties && !mods.ctrl);
    let last = *before.last()?;
    let to = if mods.shift {
        steer(last, now)
    } else if over.is_some() {
        now
    } else {
        snap(view, now, mods.alt)
    };
    let mut points = before.to_vec();
    points.push(if to.dist(last) < 0.1 {
        last + p(0.1, 0.1)
    } else {
        to
    });
    let first = points[0];
    let m = view.edit()?;
    m.attach(id, End::Finish, None);
    m.set_points(id, points);
    if let Some(s) = start {
        m.attach(id, End::Start, Some((s, first)));
    }
    if let Some(o) = &over {
        m.attach(id, End::Finish, Some((o, now)));
    }
    over
}

/// How far the box `b` of the moved shapes goes to line up with others
/// near, and which ways it does.
fn guide(view: &mut View, ids: &[Id], b: R) -> (P, (bool, bool)) {
    let most = f64::from(6.0 / view.zoom);
    let shown = view.at().back_rect(view.area);
    let mut best: [Option<(f64, f64, R)>; 2] = [None, None];
    {
        let Some(m) = view.model() else {
            return (p(0.0, 0.0), (false, false));
        };
        let moved: HashSet<&Id> = ids.iter().collect();
        let others = m
            .shapes()
            .iter()
            .filter(|s| s.kind != Kind::Line && !moved.contains(&s.id))
            .filter(|s| m.owner(&s.id) == s.id)
            .map(Shape::frame)
            // what holds it, or lies in it, is no neighbour
            .filter(|o| o.meets(&shown) && !b.grow(1.0).holds(o))
            .take(400);
        for o in others {
            let lines = [
                (
                    [o.x, o.center().x, o.right()],
                    [b.x, b.center().x, b.right()],
                ),
                (
                    [o.y, o.center().y, o.bottom()],
                    [b.y, b.center().y, b.bottom()],
                ),
            ];
            for (k, (theirs, ours)) in lines.into_iter().enumerate() {
                for t in theirs {
                    for u in ours {
                        let d = t - u;
                        if d.abs() <= most && best[k].is_none_or(|x| d.abs() < x.0.abs()) {
                            best[k] = Some((d, t, o));
                        }
                    }
                }
            }
        }
    }
    let by = p(best[0].map_or(0.0, |x| x.0), best[1].map_or(0.0, |x| x.0));
    let b = b.shift(by);
    if let Some((_, x, o)) = best[0] {
        let all = b.union(&o);
        view.guides.push((p(x, all.y), p(x, all.bottom())));
    }
    if let Some((_, y, o)) = best[1] {
        let all = b.union(&o);
        view.guides.push((p(all.x, y), p(all.right(), y)));
    }
    (by, (best[0].is_some(), best[1].is_some()))
}

/// The drag ends.
fn let_go(view: &mut View) {
    view.guides.clear();
    let Some(held) = view.drag.take() else {
        return;
    };
    match held {
        Drag::Move { ids, by, .. } if !by.is_zero() => {
            if let Some(m) = view.edit() {
                m.dropped(&ids);
            }
        }
        Drag::Point { id, k, points, .. } => {
            // a point pulled onto the line between its neighbours goes
            let n = points.len();
            if k > 0 && k + 1 < n {
                let d =
                    nex_diagram::geom::segment_distance(points[k], points[k - 1], points[k + 1]);
                if d * f64::from(view.zoom) < 4.0 {
                    let mut points = points;
                    points.remove(k);
                    if let Some(m) = view.edit() {
                        m.set_points(&id, points);
                    }
                }
            }
        }
        Drag::Part { id, moved, .. } => {
            if let Some(m) = view.edit().filter(|_| moved) {
                m.settle(&id);
            }
        }
        Drag::Shape { id, .. } => {
            let small = view
                .model()
                .and_then(|m| m.shape(&id))
                .is_some_and(|s| s.rect.w < 4.0 && s.rect.h < 4.0);
            if let Some(m) = view.edit() {
                if small {
                    let at = m.shape(&id).map_or(p(0.0, 0.0), |s| s.rect.min());
                    m.set_rect(&id, r(at.x, at.y, 100.0, 60.0), false);
                }
                m.dropped(std::slice::from_ref(&id));
            }
            used(view);
        }
        Drag::Line { id, from, .. } => {
            let short = view.model().and_then(|m| m.shape(&id)).is_some_and(|s| {
                let far = s.points.iter().map(|q| q.dist(from)).fold(0.0, f64::max);
                far * f64::from(view.zoom) < 4.0
            });
            if short {
                if let Some(m) = view.edit() {
                    m.remove(std::slice::from_ref(&id));
                }
                view.select(Vec::new());
            }
            used(view);
        }
        Drag::Pen { points, pressures } => {
            let even = pressures.len() == points.len();
            let pressures = if even { pressures } else { Vec::new() };
            if let Some(m) = view.edit() {
                m.add(New::Pen(points, pressures));
            }
        }
        Drag::Erase { ids, .. } if !ids.is_empty() => {
            if let Some(m) = view.edit() {
                m.remove(&ids);
            }
            view.select(Vec::new());
        }
        _ => {}
    }
}

/// The tool did its work.
fn used(view: &mut View) {
    if !view.keep {
        view.tool = Tool::Select;
    }
}

/// Opens the text of `id` to type in it.
fn type_in(view: &mut View, id: &str, new: bool) {
    let Some(e) = view.model().and_then(|m| m.editing(id)) else {
        return;
    };
    view.typing = Some(Typing {
        id: e.id,
        text: e.text,
        new,
        focused: false,
        style: e.style,
    });
}

/// A new text at `q`.
fn new_text(view: &mut View, q: P) {
    let id = view.edit().and_then(|m| m.add(New::Text(q)));
    if let Some(id) = id {
        view.select(vec![id.clone()]);
        type_in(view, &id, true);
    }
}

/// Puts the typed text into the diagram.
fn finish_typing(view: &mut View) {
    let Some(t) = view.typing.take() else {
        return;
    };
    let was = view
        .model()
        .and_then(|m| m.editing(&t.id))
        .map_or(String::new(), |e| e.text);
    if t.text == was && !t.new {
        return;
    }
    if let Some(m) = view.edit() {
        if t.new && t.text.trim().is_empty() {
            m.remove(std::slice::from_ref(&t.id));
            // as if nothing had been
            view.pending = false;
            view.revision = u64::MAX;
        } else {
            m.set_text(&t.id, &t.text);
        }
    }
    let ids = view.selected.clone();
    view.select(ids);
}

/// A click with the tool, and no drag.
fn use_tool(view: &mut View, s: Pos2, mods: Mods) {
    let q = view.at().back(s);
    match view.tool.clone() {
        Tool::Text => {
            let on = under(view, s).filter(|id| {
                let m = view.model();
                m.and_then(|m| m.shape(&m.owner(id)))
                    .is_some_and(|s| s.kind == Kind::Box)
            });
            match on {
                Some(id) => {
                    let id = view.model().map_or(id.clone(), |m| m.owner(&id));
                    view.select(vec![id.clone()]);
                    type_in(view, &id, false);
                }
                None => new_text(view, q),
            }
            used(view);
        }
        Tool::Shape(kind) => {
            let q = snap(view, q, mods.alt);
            let b = if kind == "frame" {
                r(q.x, q.y, 300.0, 200.0)
            } else {
                r(q.x, q.y, 120.0, 80.0)
            };
            let id = view.edit().and_then(|m| m.add(New::Shape(kind, b)));
            if let Some(id) = id {
                view.select(vec![id]);
            }
            used(view);
        }
        Tool::Line(kind) => {
            if let Some(c) = &mut view.clicks {
                // another corner
                if c.points.last().is_some_and(|l| l.dist(q) > 1.0) {
                    let q = view
                        .doc
                        .as_ref()
                        .ok()
                        .and_then(|d| d.get().shape(&c.id)?.points.last().copied())
                        .unwrap_or(q);
                    c.points.push(q);
                }
            } else if let Some(Drag::Line {
                id, from, start, ..
            }) = begin_line(view, &kind, q, None, mods)
            {
                view.clicks = Some(Clicks {
                    id,
                    points: vec![from],
                    start,
                });
            }
        }
        Tool::Eraser => {
            let mut ids = Vec::new();
            if let Some(raw) = under(view, s) {
                erase(view, &raw, &mut ids);
            }
            if let Some(m) = view.edit().filter(|_| !ids.is_empty()) {
                m.remove(&ids);
                view.select(Vec::new());
            }
        }
        Tool::Pen => {
            // a dot
            let points = vec![q, q + p(0.1, 0.1)];
            if let Some(m) = view.edit() {
                m.add(New::Pen(points, Vec::new()));
            }
        }
        Tool::Hand | Tool::Select => {}
    }
}

/// The line made click by click ends at its last corner.
fn finish_clicks(view: &mut View) {
    let Some(c) = view.clicks.take() else {
        return;
    };
    let tied = view
        .model()
        .is_some_and(|m| m.attached(&c.id, End::Finish).is_some());
    if let Some(m) = view.edit() {
        if c.points.len() < 2 && !tied {
            m.remove(std::slice::from_ref(&c.id));
        } else if !tied {
            m.set_points(&c.id, c.points);
        }
    }
    let ids = view.selected.clone();
    view.select(ids);
    used(view);
}

/// A copy of the selected shape beside it, with an arrow to it.
fn grow_copy(view: &mut View, (x, y): Edge) {
    let Some(s) = view
        .selected
        .first()
        .and_then(|id| view.model()?.shape(id))
        .cloned()
    else {
        return;
    };
    const GAP: f64 = 80.0;
    let (x, y) = (f64::from(x), f64::from(y));
    let c = s.rect.center();
    let to = c + p(x * (s.rect.w + GAP), y * (s.rect.h + GAP));
    let Some(m) = view.edit() else {
        return;
    };
    let what = m.copy(std::slice::from_ref(&s.id));
    let Some(new) = m.paste(&what, Some(to)).and_then(|v| v.into_iter().next()) else {
        return;
    };
    let a = c + p(x * s.rect.w / 2.0, y * s.rect.h / 2.0);
    let b = to - p(x * s.rect.w / 2.0, y * s.rect.h / 2.0);
    if let Some(line) = m.add(New::Line("arrow".into(), vec![a, b])) {
        m.attach(&line, End::Start, Some((&s.id, a)));
        m.attach(&line, End::Finish, Some((&new, b)));
    }
    let shown = m.shape(&new).map(Shape::frame);
    view.select(vec![new]);
    if let Some(b) = shown {
        view.reveal(&b);
    }
}

/// Draws the diagram and its panels and handles the pointer and keys.
fn draw(
    app: &mut App,
    ui: &mut Ui,
    index: usize,
    view: &mut View,
    side: &mut panels::Side,
    fonts: &Fonts,
    after: &mut Vec<i32>,
) {
    let t = app.theme;
    let tab_id = app.tabs[index].id;
    let can_edit = !app.tabs[index].view.read_only;
    let full = ui.available_rect_before_wrap();
    ui.allocate_rect(full, Sense::hover());
    // two diagrams can stand side by side: each view has panels of its own
    // (each tab would leave theirs behind when it is closed)
    let own = egui::UiBuilder::new().id_salt(("diagram_view", app.tabs[index].split.view));
    let ui = &mut ui.new_child(own.max_rect(full));
    let painter = ui.painter_at(full);
    let theirs = app.syntax.tint(&app.settings.colors);
    let tint = if side.light { Tint::OWN } else { theirs };
    let paper = view.model().and_then(|m| m.background());
    let back = draw::color(paper.unwrap_or(Color::WHITE), &tint);
    painter.rect_filled(full, 0.0, back);
    let header = Rect::from_min_size(full.min, vec2(full.width(), 34.0));
    painter.rect_filled(header, 0.0, t.bg);
    painter.line_segment(
        [header.left_bottom(), header.right_bottom()],
        Stroke::new(1.0, t.line),
    );
    let mut area = Rect::from_min_max(pos2(full.left(), header.bottom()), full.max);
    let looks = panels::Looks {
        theme: &t,
        tint,
        fonts,
        can_edit,
        tab: tab_id,
    };
    let read = view.doc.is_ok();
    if read && view.drawio {
        let r = Rect::from_min_max(pos2(area.left(), area.bottom() - 28.0), area.max);
        area.max.y = r.top();
        panels::pages(ui, view, r, &looks);
    }
    if read && !side.hidden && full.width() > 520.0 {
        if side.has_shapes(view.drawio) {
            let w = side.widths[0].min(full.width() / 3.0);
            let r = Rect::from_min_max(area.min, pos2(area.left() + w, area.bottom()));
            area.min.x = r.right();
            if let Some(what) = panels::shapes(ui, side, view.drawio, r, &looks) {
                let c = view.at().back(view.area.center());
                put(view, &what, c);
            }
        }
        let w = side.widths[1].min(full.width() / 3.0);
        let r = Rect::from_min_max(pos2(area.right() - w, area.top()), area.max);
        area.max.x = r.left();
        panels::properties(ui, side, view, r, &looks, after);
    }
    if view.area.min != area.min && view.revision != u64::MAX && !view.fit {
        // the diagram stays where it is when a panel opens
        view.pan += view.area.min - area.min;
    }
    view.area = area;
    if view.fit && area.width() > 10.0 {
        view.fit_now();
    }
    toolbar(ui, header, view, side, after, &looks, !theirs.is_own());
    if let Err(e) = &view.doc {
        painter.text(
            area.center(),
            egui::Align2::CENTER_CENTER,
            format!("This diagram could not be read: {e}\nUse Open as Text to look at the file."),
            egui::FontId::proportional(14.0),
            tint.color([0x80, 0x80, 0x80, 255]),
        );
        return;
    }
    if view.props.is_none() {
        let ids = view.selected.clone();
        view.props = view.model().map(|m| m.props(&ids));
    }

    let resp = ui.interact(
        area,
        ui.scope_id().with(("diagram", tab_id)),
        Sense::click_and_drag(),
    );
    resp.widget_info(|| {
        let m = view.model();
        let n = view.everything().len();
        let words: Vec<String> = view
            .selected
            .iter()
            .take(5)
            .filter_map(|id| Some(m?.words(id)))
            .filter(|w| !w.is_empty())
            .collect();
        let what = if view.drawio {
            "draw.io diagram"
        } else {
            "Excalidraw drawing"
        };
        let mut label = format!("{what}, {n} shapes, {} selected", view.selected.len());
        if !words.is_empty() {
            label += &format!(": {}", words.join(", "));
        }
        egui::WidgetInfo::labeled(egui::Role::Canvas, true, label)
    });
    let clip = painter.with_clip_rect(area);
    let (pointer, mods, pressure) = ui.input(|i| {
        let force = i.events.iter().rev().find_map(|e| match e {
            egui::Event::Touch { force, .. } => *force,
            _ => None,
        });
        let mods = Mods {
            shift: i.modifiers.shift,
            ctrl: i.modifiers.command || i.modifiers.ctrl,
            alt: i.modifiers.alt,
        };
        (i.pointer.hover_pos(), mods, force)
    });
    let over = pointer.filter(|s| area.contains(*s));
    if let Some(s) = over {
        view.pointer = Some(view.at().back(s));
    }
    let free = ui.memory(|m| m.focused().is_none());
    let space = free && ui.input(|i| i.key_down(Key::Space));

    // --- pointer: drags -------------------------------------------------
    if ui.input(|i| i.pointer.any_pressed()) && over.is_some() && view.typing.is_some() {
        let inside = ui
            .data(|d| d.get_temp::<Rect>(typing_id(tab_id)))
            .is_some_and(|r| over.is_some_and(|s| r.contains(s)));
        if !inside {
            finish_typing(view);
        }
    }
    crate::autoscroll::taken(&resp);
    if resp.drag_started_by(egui::PointerButton::Middle)
        || resp.drag_started_by(egui::PointerButton::Secondary)
        || space && resp.drag_started()
    {
        view.drag = Some(Drag::Pan);
    } else if resp.drag_started_by(egui::PointerButton::Primary) && view.clicks.is_none() {
        let origin = ui
            .input(|i| i.pointer.press_origin())
            .or(pointer)
            .unwrap_or(area.center());
        view.drag = take_hold(view, origin, mods, can_edit);
    }
    if resp.dragged() {
        let now = pointer.map(|s| view.at().back(s));
        // near the edge the diagram moves along
        if let (Some(s), false) = (pointer, matches!(view.drag, None | Some(Drag::Pan))) {
            let push = |v: f32, low: f32, high: f32| {
                (low + 12.0 - v).max(0.0) - (v - high + 12.0).max(0.0)
            };
            let by = vec2(
                push(s.x, area.left(), area.right()),
                push(s.y, area.top(), area.bottom()),
            );
            if by != Vec2::ZERO {
                view.pan += by.clamp(Vec2::splat(-12.0), Vec2::splat(12.0)) * 0.6;
                ui.ctx().request_repaint();
            }
        }
        drag(view, now, resp.drag_delta(), pressure, mods);
    }
    if resp.drag_stopped() {
        let_go(view);
    }
    if view.drag.is_some() && ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape)) {
        // as the document still has it
        view.drag = None;
        view.guides.clear();
        view.pending = false;
        view.revision = u64::MAX;
        ui.ctx().request_repaint();
    }
    // a line made click by click follows the pointer
    if let Some(c) = &view.clicks {
        let (id, points, start) = (c.id.clone(), c.points.clone(), c.start.clone());
        let moved = ui.input(|i| i.pointer.delta() != Vec2::ZERO);
        if let Some(s) = over.filter(|_| moved) {
            let now = view.at().back(s);
            pull(view, &id, &points, start.as_ref(), now, mods);
        }
    }
    // a shape out of the panel
    if let Some(what) = side.placing.take() {
        if ui.input(|i| i.pointer.any_down()) {
            if let Some(s) = over {
                let look = Look {
                    fonts,
                    tint,
                    hide: &[],
                    faint: &[],
                };
                let b = frame_of(&what.shapes).unwrap_or_default();
                let by = view.at().back(s) - b.center();
                let at = At {
                    origin: view.at().pos(by),
                    zoom: view.zoom,
                };
                let above = ui
                    .ctx()
                    .layer_painter(egui::LayerId::new(
                        egui::Order::Tooltip,
                        ui.scope_id().with("diagram_placing"),
                    ))
                    .with_clip_rect(area);
                view.cache.paint(&above, at, &what.shapes, look);
            }
            ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
            side.placing = Some(what);
        } else if let Some(s) = over {
            let c = view.at().back(s);
            put(view, &what, c);
        }
    }

    // --- pointer: clicks ------------------------------------------------
    if resp.clicked() || resp.secondary_clicked() || resp.double_clicked() {
        ui.memory_mut(|m| {
            if let Some(id) = m.focused() {
                m.surrender_focus(id);
            }
        });
        if let Some(s) = resp.interact_pointer_pos().or(pointer) {
            pressed(view, s, &resp, mods, can_edit);
        }
    }
    let mut to_layer = None;
    resp.context_menu(|ui| menu(ui, view, can_edit, after, &mut to_layer));
    if let Some(n) = to_layer {
        let ids = view.selected.clone();
        if let Some(m) = view.edit() {
            m.to_layer(&ids, n);
        }
        view.select(ids);
    }

    // --- pointer: wheel and pinch ---------------------------------------
    if resp.hovered() {
        let (scroll, pinch) = ui.input(|i| (i.smooth_scroll_delta(), i.zoom_delta()));
        let factor = if mods.ctrl && scroll.y != 0.0 {
            (scroll.y / 200.0).exp()
        } else {
            pinch
        };
        if factor != 1.0 {
            let at = pointer.unwrap_or(area.center());
            view.zoom_about(view.zoom * factor, at);
        } else if !mods.ctrl && scroll != Vec2::ZERO {
            view.pan += scroll;
        }
    }

    // --- drawing --------------------------------------------------------
    if view.drawio {
        grid(&clip, view, &tint);
    }
    paint(&clip, view, fonts, tint, &t);
    let held = if can_edit && view.typing.is_none() && view.clicks.is_none() {
        grips(view)
    } else {
        Vec::new()
    };
    let still = view.drag.is_none();
    if still && view.tool == Tool::Select {
        handles(&clip, &held, back, t.accent);
    }
    if view.model().is_some_and(|m| m.shapes().is_empty()) && still && side.placing.is_none() {
        let tip = if view.drawio {
            "Click a shape on the left to add it, or drag it here"
        } else {
            "Pick a tool above and draw"
        };
        clip.text(
            area.center(),
            egui::Align2::CENTER_CENTER,
            tip,
            egui::FontId::proportional(14.0),
            tint.color([0x80, 0x80, 0x80, 255]),
        );
    }
    typing(ui, view, fonts, area, &tint, tab_id);

    // --- keys -----------------------------------------------------------
    let focused = Some(index) == active_index(app) && !app.palette.open;
    if focused && view.typing.is_none() && ui.memory(|m| m.focused().is_none()) {
        keys(ui, view, can_edit, after);
        if let Some(back) = undo_key(ui) {
            // the document's undo history is the diagram's
            finish_clicks(view);
            commit(app, ui.ctx(), index, view);
            let doc = &mut app.tabs[index].doc;
            if back {
                doc.undo();
            } else {
                doc.redo();
            }
            ui.ctx().request_repaint();
        }
    }
    if side.placing.is_none() && (resp.hovered() || view.drag.is_some()) {
        let icon = cursor(view, &held, over, can_edit, space);
        ui.ctx().set_cursor_icon(icon);
    }
}

/// Puts a shape from the panel into the diagram, its middle at `c`.
fn put(view: &mut View, what: &panels::Placing, c: P) {
    let (w, h) = what.size;
    let corner = snap(view, c - p(w / 2.0, h / 2.0), false);
    let Some(m) = view.edit() else {
        return;
    };
    let ids = match &what.make {
        Make::Style(s) => {
            let b = r(corner.x, corner.y, w, h);
            m.add(New::Shape(s.clone(), b)).into_iter().collect()
        }
        Make::Line(s) => {
            let ends = vec![corner + p(0.0, h), corner + p(w, 0.0)];
            m.add(New::Line(s.clone(), ends)).into_iter().collect()
        }
        Make::Snippet(s) => m.paste(s, Some(c)).unwrap_or_default(),
    };
    m.dropped(&ids);
    let shown = frame_of(ids.iter().filter_map(|id| m.shape(id)));
    view.select(ids);
    view.tool = Tool::Select;
    if let Some(b) = shown {
        view.reveal(&b);
    }
}

/// A click, with whichever button.
fn pressed(view: &mut View, s: Pos2, resp: &egui::Response, mods: Mods, can_edit: bool) {
    if resp.secondary_clicked() {
        finish_clicks(view);
        let hit = under(view, s);
        click(view, hit, mods.shift || mods.ctrl, true);
        return;
    }
    if view.clicks.is_some() {
        if resp.double_clicked() {
            finish_clicks(view);
        } else {
            use_tool(view, s, mods);
        }
        return;
    }
    if view.tool != Tool::Select {
        if can_edit && !resp.double_clicked() {
            use_tool(view, s, mods);
        }
        return;
    }
    let raw = under(view, s);
    if !resp.double_clicked() {
        if can_edit {
            if let Some(Grip::Out(side)) = grip_at(view, &grips(view), s) {
                grow_copy(view, side);
                return;
            }
        }
        click(view, raw, mods.shift || mods.ctrl, false);
        return;
    }
    if let (true, Some(Grip::Part(_)), [id]) =
        (can_edit, grip_at(view, &grips(view), s), &view.selected[..])
    {
        // a part that was moved: the connector finds its own way again
        let (id, was) = (id.clone(), view.pending);
        if view.edit().is_some_and(|m| m.straighten(&id)) {
            return;
        }
        view.pending = was;
    }
    let Some(raw) = raw else {
        // inside a hollow shape: its text
        let q = view.at().back(s);
        let hollow = view.model().and_then(|m| {
            let inside = m.shapes().iter().rev().find(|s| {
                let own = q.rotate(s.rect.center(), -s.angle);
                s.kind == Kind::Box && !s.locked && s.rect.contains(own)
            })?;
            Some(m.owner(&inside.id))
        });
        if can_edit {
            match hollow {
                Some(id) => {
                    view.select(vec![id.clone()]);
                    type_in(view, &id, false);
                }
                None => new_text(view, q),
            }
        }
        return;
    };
    let owner = view.model().map_or(raw.clone(), |m| m.owner(&raw));
    // out of its group first, then its text
    let alone = matches!(&view.selected[..], [id] if *id == owner || *id == raw);
    let id = if view.drawio { raw } else { owner };
    if view.selected[..] != [id.clone()] {
        view.select(vec![id.clone()]);
    }
    if can_edit && (alone || view.drawio) {
        type_in(view, &id, false);
    }
}

fn typing_id(tab: u64) -> egui::Id {
    egui::Id::unique(("diagram_typing", tab))
}

/// The field to type a text in, where the text is.
fn typing(ui: &mut Ui, view: &mut View, fonts: &Fonts, area: Rect, tint: &Tint, tab: u64) {
    let at = view.at();
    let ready = fonts::Ready::now(ui.ctx());
    let Some(t) = &mut view.typing else {
        return;
    };
    let mut style = t.style.clone();
    let mut span = style.spans.first().cloned().unwrap_or_default();
    // the caret stands where the next letter goes
    span.text = if t.text.is_empty() {
        "x".into()
    } else {
        t.text.clone()
    };
    if t.text.ends_with('\n') {
        span.text.push('x');
    }
    style.spans = vec![span.clone()];
    let laid = nex_diagram::text::layout(&style, &**fonts);
    let mut b = laid.area;
    if style.wrap {
        (b.x, b.w) = (style.area.x, style.area.w);
    }
    let size = (span.size as f32 * at.zoom).clamp(6.0, 400.0);
    let more = if style.wrap { 0.0 } else { size * 1.2 };
    let spot = at.rect(&b);
    let left = match style.h {
        Align::Start => spot.left(),
        Align::Middle => spot.left() - more / 2.0,
        Align::End => spot.left() - more,
    };
    let field = Rect::from_min_size(
        pos2(left, spot.top()),
        vec2((spot.width() + more).max(size), spot.height().max(size)),
    );
    let (family, _) = ready.family(span.face, span.bold);
    let ink = draw::color(span.color.unwrap_or(style.color), tint);
    let align = match style.h {
        Align::Start => egui::Align::Min,
        Align::Middle => egui::Align::Center,
        Align::End => egui::Align::Max,
    };
    let id = typing_id(tab);
    let mut inner = ui.new_child(egui::UiBuilder::new().max_rect(field));
    inner.set_clip_rect(area);
    let edit = egui::TextEdit::multiline(&mut t.text)
        .id(id.with("field"))
        .font(egui::FontId::new(size, family))
        .text_color(ink)
        .frame(egui::Frame::NONE)
        .margin(egui::Margin::ZERO)
        .align(egui::Align2([align, egui::Align::Min]))
        .desired_rows(1)
        .desired_width(field.width())
        .lock_focus(true)
        .cursor_at_end(true);
    let out = edit.show(&mut inner);
    let resp = out.response.response;
    ui.data_mut(|d| d.insert_temp(id, resp.rect));
    ui.painter_at(area).rect_stroke(
        resp.rect.expand(3.0),
        2.0,
        Stroke::new(1.0, ink.gamma_multiply(0.35)),
        egui::StrokeKind::Outside,
    );
    if !t.focused {
        t.focused = true;
        resp.request_focus();
        if !t.new {
            // a text that is there is selected, to replace it or go on
            let mut state = out.state;
            let all = egui::text::CCursorRange::two(
                egui::text::CCursor::new(0),
                egui::text::CCursor::new(t.text.chars().count()),
            );
            state.cursor.set_char_range(Some(all));
            state.store(ui.ctx(), id.with("field"));
        }
        ui.ctx().request_repaint();
        return;
    }
    // (taken away: the keys of the diagram come next)
    let done = ui.input_mut(|i| {
        let escape = i.key_pressed(Key::Escape);
        let enter = i.modifiers.command && i.key_pressed(Key::Enter);
        i.consume_key(Modifiers::NONE, Key::Escape);
        i.consume_key(Modifiers::COMMAND, Key::Enter);
        escape || enter
    });
    if done || !resp.has_focus() {
        resp.surrender_focus();
        finish_typing(view);
        ui.ctx().request_repaint();
    }
}

/// Draws the shapes, and what is selected.
fn paint(clip: &Painter, view: &mut View, fonts: &Fonts, tint: Tint, t: &Theme) {
    let at = view.at();
    let Ok(doc) = &view.doc else {
        return;
    };
    let m = doc.get();
    let shapes = m.shapes();
    let mut hide: Vec<Id> = Vec::new();
    if let Some(t) = &view.typing {
        hide.push(t.id.clone());
        let label = shapes
            .iter()
            .find(|s| s.id != t.id && !view.drawio && m.owner(&s.id) == t.id);
        hide.extend(label.map(|s| s.id.clone()));
    }
    let mut faint: Vec<Id> = Vec::new();
    if let Some(Drag::Erase { ids, .. }) = &view.drag {
        if !ids.is_empty() {
            let gone = |s: &&Shape| ids.contains(&s.id) || ids.contains(&m.owner(&s.id));
            faint.extend(shapes.iter().filter(gone).map(|s| s.id.clone()));
        }
    }
    let look = Look {
        fonts,
        tint,
        hide: &hide,
        faint: &faint,
    };
    view.cache.paint(clip, at, shapes, look);

    let accent = t.accent;
    // the frames of what is selected
    let still = !matches!(
        view.drag,
        Some(Drag::Shape { .. } | Drag::Line { .. } | Drag::Turn { .. })
    ) && view.clicks.is_none();
    if still {
        let one = view.selected.len() == 1;
        for id in view.selected.iter().take(2000) {
            let Some(s) = m.shape(id) else {
                continue;
            };
            if s.kind == Kind::Line {
                if !one {
                    let l: Vec<Pos2> = s.points.iter().map(|q| at.pos(*q)).collect();
                    let c = accent.gamma_multiply(0.45);
                    clip.add(egui::Shape::line(l, Stroke::new(3.0, c)));
                }
                continue;
            }
            let b = s.rect.grow(f64::from(3.0 / view.zoom));
            let c = s.rect.center();
            let l = b.corners().map(|q| at.pos(q.rotate(c, s.angle)));
            let line = Stroke::new(
                1.0,
                if one {
                    accent
                } else {
                    accent.gamma_multiply(0.6)
                },
            );
            clip.add(egui::Shape::closed_line(l.to_vec(), line));
        }
        if !one {
            if let Some(b) = view.frame() {
                clip.rect_stroke(
                    at.rect(&b).expand(3.0),
                    0.0,
                    Stroke::new(1.0, accent),
                    egui::StrokeKind::Middle,
                );
            }
        }
    }
    // what an end would hold on to
    let over = match &view.drag {
        Some(Drag::Line { over, .. } | Drag::Point { over, .. }) => over.clone(),
        None => view
            .clicks
            .as_ref()
            .and_then(|c| m.attached(&c.id, End::Finish)),
        _ => None,
    };
    let hovers = view.drag.is_none()
        && view.clicks.is_none()
        && matches!(&view.tool, Tool::Line(k) if view.drawio || k != "line");
    let over = over.or_else(|| {
        let q = view.pointer.filter(|_| hovers)?;
        m.target(q, f64::from(view.zoom), "")
    });
    if let Some(s) = over.and_then(|id| m.shape(&id)) {
        let c = s.rect.center();
        let l = s.rect.corners().map(|q| at.pos(q.rotate(c, s.angle)));
        let line = Stroke::new(4.0, accent.gamma_multiply(0.4));
        clip.add(egui::Shape::closed_line(l.to_vec(), line));
    }
    for (a, b) in &view.guides {
        let c = Color32::from_rgb(0xff, 0x44, 0x88);
        clip.line_segment([at.pos(*a), at.pos(*b)], Stroke::new(1.0, c));
    }
    match &view.drag {
        Some(Drag::Lasso { from, to, .. }) => {
            clip.rect(
                Rect::from_two_pos(at.pos(*from), at.pos(*to)),
                0.0,
                accent.gamma_multiply(0.10),
                Stroke::new(1.0, accent),
                egui::StrokeKind::Inside,
            );
        }
        Some(Drag::Pen { points, pressures }) => {
            // as it will look
            let prop = |key: &str| {
                let p = view.props.iter().flatten().find(|p| p.key == key);
                p.and_then(|p| p.value.clone())
            };
            let width = match prop("strokeWidth") {
                Some(Value::Num(w)) => w,
                _ => 1.0,
            };
            let ink = match prop("strokeColor") {
                Some(Value::Color(Some(c))) => c,
                _ => Color::BLACK,
            };
            let items = if view.drawio {
                let path = Path::poly(points, false);
                nex_diagram::geom::Item::line(path, nex_diagram::geom::Line::solid(ink, width))
            } else {
                let edge = nex_diagram::freehand::outline(points, pressures, width * 4.25, false);
                nex_diagram::geom::Item::Path {
                    path: nex_diagram::freehand::smooth(&edge),
                    fill: Some(Fill::from(ink)),
                    line: None,
                }
            };
            let shape = Shape {
                id: "drawing".into(),
                extent: R::around(points.iter().copied())
                    .unwrap_or_default()
                    .grow(width * 5.0),
                items: Arc::new(vec![items]),
                rev: model::fresh(),
                ..Default::default()
            };
            view.cache.paint(clip, at, &[shape], look);
        }
        _ => {}
    }
}

fn handles(clip: &Painter, held: &[(Grip, Pos2)], back: Color32, accent: Color32) {
    let ring = Stroke::new(1.5, accent);
    for (g, s) in held {
        match g {
            Grip::Edge(_) => {
                let r = Rect::from_center_size(*s, Vec2::splat(7.0));
                clip.rect(r, 1.5, back, ring, egui::StrokeKind::Middle);
            }
            Grip::Turn => {
                clip.circle(*s, 5.0, back, ring);
                clip.circle_filled(*s, 1.5, accent);
            }
            Grip::Point(_) => {
                clip.circle(*s, 5.0, back, ring);
            }
            Grip::Between(_) | Grip::Part(_) => {
                clip.circle_filled(*s, 3.5, accent.gamma_multiply(0.6));
            }
            Grip::Out((x, y)) => {
                // a small arrow head
                let d = vec2(f32::from(*x), f32::from(*y));
                let n = d.rot90();
                let l = vec![*s + d * 5.0, *s - d * 3.0 + n * 5.0, *s - d * 3.0 - n * 5.0];
                let c = accent.gamma_multiply(0.55);
                clip.add(egui::Shape::convex_polygon(l, c, Stroke::NONE));
            }
        }
    }
}

fn cursor(
    view: &View,
    grips: &[(Grip, Pos2)],
    over: Option<Pos2>,
    can_edit: bool,
    space: bool,
) -> egui::CursorIcon {
    use egui::CursorIcon as C;
    let edge = |side: Edge| match side {
        (0, _) => C::ResizeVertical,
        (_, 0) => C::ResizeHorizontal,
        (x, y) if x == y => C::ResizeNwSe,
        _ => C::ResizeNeSw,
    };
    match &view.drag {
        Some(Drag::Pan) => C::Grabbing,
        Some(Drag::Move { .. }) => C::Move,
        Some(Drag::Resize { edge: e, .. }) => edge(*e),
        Some(Drag::Turn { .. }) => C::Grabbing,
        Some(_) => C::Crosshair,
        None if space || view.tool == Tool::Hand => C::Grab,
        None if view.tool == Tool::Text => C::Text,
        None if view.tool != Tool::Select => C::Crosshair,
        None => {
            let Some(s) = over else {
                return C::Default;
            };
            match grip_at(view, grips, s).filter(|_| can_edit) {
                Some(Grip::Edge(e)) => edge(e),
                Some(Grip::Turn) => C::Grab,
                Some(Grip::Out(_)) => C::Crosshair,
                Some(_) => C::PointingHand,
                None if under(view, s).is_some() => C::Move,
                None => C::Default,
            }
        }
    }
}

/// The dots shapes snap to.
fn grid(clip: &Painter, view: &View, tint: &Tint) {
    let step = view.model().map_or(0.0, |m| m.grid()) as f32;
    if step <= 0.0 {
        return;
    }
    let mut s = step * view.zoom;
    while s < 12.0 {
        s *= 2.0;
    }
    let dot = tint.ink().gamma_multiply(0.16);
    let (area, origin) = (view.area, view.at().origin);
    let first = |from: f32, origin: f32| origin + ((from - origin) / s).ceil() * s;
    // one mesh: there are thousands
    let mut mesh = egui::Mesh::default();
    let mut y = first(area.top(), origin.y);
    while y < area.bottom() {
        let mut x = first(area.left(), origin.x);
        while x < area.right() {
            mesh.add_colored_rect(Rect::from_center_size(pos2(x, y), Vec2::splat(1.0)), dot);
            x += s;
        }
        y += s;
    }
    clip.add(egui::Shape::mesh(mesh));
}

/// A tool's picture in `r`.
fn icon(painter: &Painter, r: Rect, tool: &Tool, ink: Color32) {
    let line = Stroke::new(1.4, ink);
    let c = r.center();
    let at = |x: f32, y: f32| c + vec2(x, y);
    let draw = |l: &[Pos2], closed: bool| {
        let l = l.to_vec();
        painter.add(if closed {
            egui::Shape::closed_line(l, line)
        } else {
            egui::Shape::line(l, line)
        });
    };
    match tool {
        Tool::Hand => {
            for (x, y) in [(1.0, 0.0), (-1.0, 0.0), (0.0, 1.0), (0.0, -1.0f32)] {
                let v = vec2(x, y);
                let n = v.rot90();
                let tip = c + v * 7.5;
                draw(&[c, tip], false);
                draw(
                    &[tip - v * 3.0 + n * 2.5, tip, tip - v * 3.0 - n * 2.5],
                    false,
                );
            }
        }
        Tool::Select => draw(
            &[
                at(-4.5, -7.0),
                at(-4.5, 5.5),
                at(-1.2, 2.5),
                at(1.2, 7.0),
                at(3.2, 6.0),
                at(1.0, 1.6),
                at(5.0, 1.4),
            ],
            true,
        ),
        Tool::Shape(k) if k == "rectangle" => {
            let b = Rect::from_center_size(c, vec2(14.0, 11.0));
            painter.rect_stroke(b, 2.0, line, egui::StrokeKind::Middle);
        }
        Tool::Shape(k) if k == "diamond" => {
            draw(
                &[at(0.0, -7.5), at(7.5, 0.0), at(0.0, 7.5), at(-7.5, 0.0)],
                true,
            );
        }
        Tool::Shape(k) if k == "ellipse" => {
            painter.circle_stroke(c, 6.8, line);
        }
        Tool::Shape(_) => {
            for (x, y) in [(-4.5, 0.0), (4.5, 0.0f32)] {
                draw(&[at(x, y - 7.5), at(x, y + 7.5)], false);
                draw(&[at(-7.5, x), at(7.5, x)], false);
            }
        }
        Tool::Line(k) if k == "line" => draw(&[at(-7.0, 5.0), at(7.0, -5.0)], false),
        Tool::Line(_) => {
            draw(&[at(-7.0, 0.0), at(7.0, 0.0)], false);
            draw(&[at(2.5, -4.5), at(7.0, 0.0), at(2.5, 4.5)], false);
        }
        Tool::Pen => {
            draw(
                &[
                    at(-6.5, 6.5),
                    at(-5.0, 2.0),
                    at(4.0, -7.0),
                    at(7.0, -4.0),
                    at(-2.0, 5.0),
                ],
                true,
            );
            draw(&[at(1.8, -4.8), at(4.8, -1.8)], false);
        }
        Tool::Text => {
            draw(
                &[at(-5.5, -4.0), at(-5.5, -6.5), at(5.5, -6.5), at(5.5, -4.0)],
                false,
            );
            draw(&[at(0.0, -6.5), at(0.0, 6.5)], false);
            draw(&[at(-2.5, 6.5), at(2.5, 6.5)], false);
        }
        Tool::Eraser => {
            draw(
                &[
                    at(-7.0, 1.5),
                    at(1.0, -6.5),
                    at(6.5, -1.0),
                    at(-1.0, 6.5),
                    at(-3.0, 6.5),
                ],
                true,
            );
            draw(&[at(-3.2, -2.3), at(2.4, 3.2)], false);
        }
    }
}

fn toolbar(
    ui: &mut Ui,
    header: Rect,
    view: &mut View,
    side: &panels::Side,
    after: &mut Vec<i32>,
    looks: &panels::Looks,
    tinted: bool,
) {
    let (t, can_edit) = (looks.theme, looks.can_edit);
    let mut hui = ui.new_child(egui::UiBuilder::new().max_rect(header.shrink2(vec2(8.0, 2.0))));
    hui.set_clip_rect(header.intersect(ui.clip_rect()));
    let read = view.doc.is_ok();
    let find_id = ui.scope_id().with("diagram_find");
    // a narrow view has the buttons in menus
    let width = header.width() - if view.find.is_some() { 230.0 } else { 0.0 };
    let (short, tiny) = (width < 900.0, width < 640.0);
    hui.horizontal_centered(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        for (tool, tip, _) in tools(view.drawio) {
            let on = view.tool == tool;
            let looks = matches!(tool, Tool::Hand | Tool::Select);
            let enabled = read && (can_edit || looks);
            let (r, resp) = ui.allocate_exact_size(vec2(26.0, 26.0), Sense::click());
            resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, enabled, on, tip));
            if on {
                let fill = ui.visuals().selection.bg_fill;
                ui.painter().rect_filled(r, 4.0, fill);
            } else if resp.hovered() && enabled {
                ui.painter().rect_filled(r, 4.0, t.hot_bg);
            }
            let ink = if enabled { t.text } else { t.disabled_text };
            icon(ui.painter(), r, &tool, ink);
            if resp.on_hover_text(crate::shortcuts::shown(tip)).clicked() && enabled {
                finish_clicks(view);
                view.tool = tool;
            }
        }
        if !tiny
            && ui
                .selectable_label(view.keep, "Keep")
                .on_hover_text("Keep the tool after drawing (Q)")
                .clicked()
        {
            view.keep = !view.keep;
        }
        ui.separator();
        ui.add_enabled_ui(read && !tiny, |ui| {
            if tiny {
                return;
            }
            ui.menu_button("Insert", |ui| insert_menu(ui, after));
            ui.menu_button("Export", |ui| export_menu(ui, after))
                .response
                .on_hover_text("Save the diagram as a drawing or a picture");
            after.extend(crate::redraw::button(ui, format_of(view)));
            if view.find.is_none()
                && ui
                    .button("Find")
                    .on_hover_text(crate::shortcuts::shown("Find text (Ctrl+F)"))
                    .clicked()
            {
                after.push(CMD_FIND);
            }
        });
        if view.find.is_some() {
            find_field(ui, view, find_id, t);
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let mut entries = vec![
                (
                    "Open as Text",
                    "Show the file itself in the editor",
                    CMD_AS_TEXT,
                    false,
                ),
                (
                    "Panels",
                    "The shapes and the properties",
                    CMD_PANELS,
                    !side.hidden,
                ),
            ];
            if tinted {
                entries.push((
                    "Original",
                    "The colours in the file, as it is exported and printed",
                    CMD_LIGHT,
                    side.light,
                ));
            }
            entries.push((
                "Fit",
                "Zoom to fit the diagram (Ctrl+0)",
                CMD_ZOOM_FIT,
                false,
            ));
            if short {
                ui.menu_button("More", |ui| {
                    if tiny {
                        ui.add_enabled_ui(read, |ui| {
                            ui.scroll_menu_button("Insert", |ui| insert_menu(ui, after));
                            ui.scroll_menu_button("Export", |ui| export_menu(ui, after));
                            after.extend(crate::redraw::button(ui, format_of(view)));
                        });
                        entries.push(("Find", "Find text (Ctrl+F)", CMD_FIND, false));
                    }
                    entries.push(("Actual Size", "Ctrl+1", CMD_ZOOM_RESET, false));
                    entries.push(("Zoom In", "Ctrl+Plus", CMD_ZOOM_IN, false));
                    entries.push(("Zoom Out", "Ctrl+Minus", CMD_ZOOM_OUT, false));
                    for (label, tip, id, on) in entries {
                        if ui
                            .selectable_label(on, label)
                            .on_hover_text(crate::shortcuts::shown(tip))
                            .clicked()
                        {
                            after.push(id);
                            ui.close();
                        }
                    }
                });
                return;
            }
            for (label, tip, id, on) in entries {
                if ui
                    .selectable_label(on, label)
                    .on_hover_text(crate::shortcuts::shown(tip))
                    .clicked()
                {
                    after.push(id);
                }
            }
            for (label, tip, id) in [
                ("+", "Zoom In (Ctrl+Plus)", CMD_ZOOM_IN),
                ("−", "Zoom Out (Ctrl+Minus)", CMD_ZOOM_OUT),
            ] {
                if id == CMD_ZOOM_OUT
                    && ui
                        .selectable_label(false, format!("{:.0}%", view.zoom * 100.0))
                        .on_hover_text(crate::shortcuts::shown("Actual Size (Ctrl+1)"))
                        .clicked()
                {
                    after.push(CMD_ZOOM_RESET);
                }
                if ui
                    .button(label)
                    .on_hover_text(crate::shortcuts::shown(tip))
                    .clicked()
                {
                    after.push(id);
                }
            }
        });
    });
}

fn format_of(view: &View) -> nex_redraw::Format {
    if view.drawio {
        nex_redraw::Format::Drawio
    } else {
        nex_redraw::Format::Excalidraw
    }
}

fn find_field(ui: &mut Ui, view: &mut View, id: egui::Id, t: &Theme) {
    let Some(find) = &mut view.find else {
        return;
    };
    let resp = ui.add(
        egui::TextEdit::singleline(&mut find.text)
            .id(id)
            .hint_text("Find in the diagram")
            .desired_width(150.0),
    );
    if !find.focused {
        find.focused = true;
        resp.request_focus();
    }
    let (enter, shift, escape) = ui.input(|i| {
        (
            i.key_pressed(Key::Enter),
            i.modifiers.shift,
            i.key_pressed(Key::Escape),
        )
    });
    let needle = find.text.to_lowercase();
    let found = view.found(&needle).len();
    if resp.changed() && found > 0 {
        view.select(Vec::new());
        view.find_next(true);
    }
    if resp.lost_focus() && enter {
        view.find_next(!shift);
        resp.request_focus();
    }
    if !needle.is_empty() {
        let c = if found == 0 { t.error } else { t.dim_text };
        ui.colored_label(c, format!("{found} found"));
    }
    if ui
        .small_button("✕")
        .on_hover_text("Close (Escape)")
        .clicked()
        || (resp.lost_focus() && escape)
    {
        view.find = None;
    }
}

fn insert_menu(ui: &mut Ui, after: &mut Vec<i32>) {
    for (label, id) in [
        ("Picture...", CMD_PICTURE),
        ("Shape Library...", CMD_LIBRARY),
    ] {
        if ui.button(label).clicked() {
            after.push(id);
            ui.close();
        }
    }
}

fn export_menu(ui: &mut Ui, after: &mut Vec<i32>) {
    for (label, id) in [
        ("SVG drawing (.svg)...", CMD_SVG),
        ("PNG picture (.png)...", CMD_PNG),
        ("PDF document (.pdf)...", CMD_PDF),
        ("Copy as Picture", CMD_COPY_IMAGE),
        ("Copy as SVG", CMD_COPY_SVG),
    ] {
        if ui.button(label).clicked() {
            after.push(id);
            ui.close();
        }
    }
}

fn menu(
    ui: &mut Ui,
    view: &View,
    can_edit: bool,
    after: &mut Vec<i32>,
    to_layer: &mut Option<usize>,
) {
    use crate::resources::cmd::IDM_EDIT_PASTE;
    let n = view.selected.len();
    let m = view.model();
    let mut entry = |ui: &mut Ui, on: bool, label: &str, id: i32| {
        if ui
            .add_enabled(on, egui::Button::new(crate::shortcuts::shown(label)))
            .clicked()
        {
            after.push(id);
            ui.close();
        }
    };
    let some = can_edit && n > 0;
    if n > 0 {
        let link = match &view.selected[..] {
            [id] => m.and_then(|m| m.link(id)),
            _ => None,
        };
        let safe = |l: &String| {
            let l = l.trim().to_ascii_lowercase();
            ["https://", "http://", "mailto:"]
                .iter()
                .any(|s| l.starts_with(s))
        };
        if let Some(link) = link.filter(safe) {
            if ui.button("Open Link").on_hover_text(&link).clicked() {
                ui.ctx().open_url(egui::OpenUrl::new_tab(link.trim()));
                ui.close();
            }
            ui.separator();
        }
        let grouped = m.is_some_and(|m| m.grouped(&view.selected));
        entry(ui, some && n > 1, "Group (Ctrl+G)", CMD_GROUP);
        entry(ui, some && grouped, "Ungroup (Ctrl+Shift+G)", CMD_UNGROUP);
        ui.add_enabled_ui(some && n > 1, |ui| {
            ui.scroll_menu_button("Align", |ui| {
                for (i, (name, _)) in LINES.iter().enumerate() {
                    entry(ui, true, name, CMD_LINE_UP + i as i32);
                }
            });
        });
        entry(ui, some, "Bring to Front", CMD_FRONT);
        entry(ui, some, "Bring Forward", CMD_FORWARD);
        entry(ui, some, "Send Backward", CMD_BACKWARD);
        entry(ui, some, "Send to Back", CMD_BACK);
        let layers = m.map_or(Vec::new(), |m| m.layers());
        if layers.len() > 1 {
            ui.add_enabled_ui(some, |ui| {
                ui.scroll_menu_button("Move to Layer", |ui| {
                    for (i, layer) in layers.iter().enumerate().rev() {
                        if ui.button(&layer.name).clicked() {
                            *to_layer = Some(i);
                            ui.close();
                        }
                    }
                });
            });
        }
        entry(ui, some, "Lock", CMD_LOCK);
        entry(ui, true, "Add to My Library", CMD_TO_LIBRARY);
        ui.separator();
        entry(ui, some, "Cut", CMD_CUT);
        entry(ui, true, "Copy", CMD_COPY);
    }
    entry(ui, can_edit, "Paste", IDM_EDIT_PASTE);
    if n > 0 {
        entry(ui, some, "Duplicate", CMD_DUPLICATE);
        entry(ui, some, "Delete", CMD_DELETE);
    } else {
        entry(ui, true, "Select All", CMD_SELECT_ALL);
        let locked = m.is_some_and(|m| m.shapes().iter().any(|s| s.locked));
        entry(ui, can_edit && locked, "Unlock Everything", CMD_UNLOCK_ALL);
    }
    ui.separator();
    ui.scroll_menu_button("Export", |ui| export_menu(ui, after));
    after.extend(crate::redraw::button(ui, format_of(view)));
}

fn undo_key(ui: &Ui) -> Option<bool> {
    ui.input_mut(|i| {
        if i.consume_key(Modifiers::COMMAND | Modifiers::SHIFT, Key::Z)
            || i.consume_key(Modifiers::COMMAND, Key::Y)
        {
            Some(false)
        } else if i.consume_key(Modifiers::COMMAND, Key::Z) {
            Some(true)
        } else {
            None
        }
    })
}

fn keys(ui: &Ui, view: &mut View, can_edit: bool, after: &mut Vec<i32>) {
    let mut text = None;
    let mut image = None;
    let mut nudge = p(0.0, 0.0);
    let (mut enter, mut escape) = (false, false);
    let mut tool = None;
    let mut keep = false;
    let all = tools(view.drawio);
    let step = view.model().map_or(0.0, |m| m.grid());
    let step = if step > 0.0 { step } else { 1.0 };
    ui.input_mut(|i| {
        i.events.retain(|e| match e {
            egui::Event::Copy => {
                after.push(CMD_COPY);
                false
            }
            egui::Event::Cut => {
                after.push(CMD_CUT);
                false
            }
            egui::Event::Paste(t) => {
                text = Some(t.clone());
                false
            }
            egui::Event::PasteImage(p) => {
                image = Some(p.clone());
                false
            }
            _ => true,
        });
        const CTRL: Modifiers = Modifiers::COMMAND;
        const NONE: Modifiers = Modifiers::NONE;
        let shifted = Modifiers::COMMAND | Modifiers::SHIFT;
        for (m, key, id) in [
            (NONE, Key::Delete, CMD_DELETE),
            (NONE, Key::Backspace, CMD_DELETE),
            (shifted, Key::G, CMD_UNGROUP),
            (CTRL, Key::G, CMD_GROUP),
            (shifted, Key::U, CMD_UNGROUP),
            (CTRL, Key::A, CMD_SELECT_ALL),
            (CTRL, Key::D, CMD_DUPLICATE),
            (shifted, Key::CloseBracket, CMD_FRONT),
            (shifted, Key::OpenBracket, CMD_BACK),
            (CTRL, Key::CloseBracket, CMD_FORWARD),
            (CTRL, Key::OpenBracket, CMD_BACKWARD),
            (CTRL, Key::Plus, CMD_ZOOM_IN),
            (CTRL, Key::Equals, CMD_ZOOM_IN),
            (CTRL, Key::Minus, CMD_ZOOM_OUT),
            (CTRL, Key::Num0, CMD_ZOOM_FIT),
            (CTRL, Key::Num1, CMD_ZOOM_RESET),
        ] {
            if i.consume_key(m, key) {
                after.push(id);
            }
        }
        escape = i.consume_key(NONE, Key::Escape);
        enter = i.consume_key(NONE, Key::Enter) || i.consume_key(NONE, Key::F2);
        for (key, x, y) in [
            (Key::ArrowLeft, -1.0, 0.0),
            (Key::ArrowRight, 1.0, 0.0),
            (Key::ArrowUp, 0.0, -1.0),
            (Key::ArrowDown, 0.0, 1.0),
        ] {
            if i.consume_key(NONE, key) {
                nudge = nudge + p(x, y) * step;
            }
            if i.consume_key(Modifiers::SHIFT, key) {
                nudge = nudge + p(x, y) * if step > 1.0 { 1.0 } else { 5.0 };
            }
        }
        for (t, _, letters) in all {
            for key in letters {
                if i.consume_key(NONE, *key) {
                    tool = Some(t.clone());
                }
            }
        }
        keep = i.consume_key(NONE, Key::Q);
        // (the letters are no text for anybody)
        i.events.retain(|e| !matches!(e, egui::Event::Text(_)));
    });
    if keep {
        view.keep = !view.keep;
    }
    if let Some(t) = tool.filter(|t| can_edit || matches!(t, Tool::Hand | Tool::Select)) {
        finish_clicks(view);
        view.tool = t;
    }
    if escape || enter {
        if view.clicks.is_some() {
            finish_clicks(view);
            return;
        }
        if escape {
            if view.tool == Tool::Select {
                view.select(Vec::new());
            }
            view.tool = Tool::Select;
        }
    }
    if !can_edit {
        return;
    }
    if enter {
        if let [id] = &view.selected[..] {
            let id = id.clone();
            type_in(view, &id, false);
        }
    }
    let ids = view.selected.clone();
    if !nudge.is_zero() && !ids.is_empty() {
        if let Some(m) = view.edit() {
            m.translate(&ids, nudge);
        }
    }
    let at = view.pointer.unwrap_or_else(|| {
        let c = view.area.center();
        view.at().back(c)
    });
    if let Some(image) = image {
        if let Ok(data) = png(&image) {
            let _ = add_picture(view, data, Some(at));
        }
    }
    if let Some(text) = text {
        paste(view, &text, at);
    }
}

/// Pastes shapes, a drawing, or text as a text of its own.
fn paste(view: &mut View, text: &str, at: P) {
    if text.trim().is_empty() {
        return;
    }
    let was = view.pending;
    if let Some(new) = view.edit().and_then(|m| m.paste(text, Some(at))) {
        view.select(new);
        view.tool = Tool::Select;
        return;
    }
    view.pending = was;
    if text.trim_start().starts_with("<svg") && add_picture(view, text.into(), Some(at)).is_ok() {
        return;
    }
    let id = view.edit().and_then(|m| {
        let id = m.add(New::Text(at))?;
        m.set_text(&id, text.trim_end());
        Some(id)
    });
    view.select(id.into_iter().collect());
}
