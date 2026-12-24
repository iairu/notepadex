//! The diagram in its tab: the toolbar, the pointer and the keys.

use super::*;
use egui::{pos2, vec2, Color32, FontId, Key, Modifiers, Pos2, Rect, Sense, Stroke, Ui, Vec2};
use nex_umlet::file::{snap_pt, GRID};
use nex_umlet::relation;

/// How near (in screen points) the pointer takes hold of something.
const REACH: f32 = 8.0;

/// The edges and corners that resize an element.
const SIDES: [(i8, i8); 8] = [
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
    paint::fonts::look_up(ui.ctx());
    app.umlet.side.load();
    let tab_id = app.tabs[index].id;
    let mut view = app.umlet.views.remove(&tab_id).unwrap_or_else(View::new);
    let mut side = std::mem::take(&mut app.umlet.side);
    sync(app, index, &mut view);
    let mut after = Vec::new();
    let change = draw(app, ui, index, &mut view, &mut side, &mut after);
    commit(app, ui.ctx(), index, &mut view, change);
    app.umlet.views.insert(tab_id, view);
    app.umlet.side = side;
    if !after.is_empty() && index != app.active {
        app.activate(index);
    }
    app.pending_commands.append(&mut after);
}

/// What the pointer can take hold of on the selected element.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Grip {
    Edge(i8, i8),
    /// A point of the relation.
    Point(usize),
    /// The square that moves the whole relation.
    Whole,
}

/// The grips of the one selected element, on the screen.
fn grips(view: &View) -> Vec<(Grip, Pos2)> {
    let (Ok(d), [i]) = (&view.diagram, &view.selected[..]) else {
        return Vec::new();
    };
    let Some(e) = d.elements.get(*i) else {
        return Vec::new();
    };
    let at = view.at();
    if e.is_relation() {
        let points = relation::points(e);
        let mut out: Vec<_> = points
            .iter()
            .enumerate()
            .map(|(k, p)| (Grip::Point(k), at.pos(*p)))
            .collect();
        let middle = at.pos(relation::middle(&points).0);
        if out.iter().all(|(_, p)| p.distance(middle) > REACH * 1.5) {
            out.push((Grip::Whole, middle));
        }
        return out;
    }
    let look = nex_umlet::Look {
        size: d.font_size(),
        ..nex_umlet::Look::PRINT
    };
    if nex_umlet::draw(e, &look).size.is_some() {
        // its text says how large it is
        return Vec::new();
    }
    let r = at.rect(&e.rect);
    SIDES
        .into_iter()
        .map(|(x, y)| {
            let p = r.center() + r.size() / 2.0 * vec2(x.into(), y.into());
            (Grip::Edge(x, y), p)
        })
        .collect()
}

/// The grip at screen point `p`: an edge is one as a whole.
fn grip_at(view: &View, grips: &[(Grip, Pos2)], p: Pos2) -> Option<Grip> {
    let near = grips
        .iter()
        .map(|(g, q)| (*g, q.distance(p)))
        .filter(|(_, d)| *d <= REACH)
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(g, _)| g);
    if near.is_some() || !matches!(grips.first(), Some((Grip::Edge(..), _))) {
        return near;
    }
    let d = view.diagram.as_ref().ok()?;
    let r = view
        .at()
        .rect(&d.elements.get(*view.selected.first()?)?.rect);
    let on = |a: f32, b: f32| (a - b).abs() <= 4.0;
    if !r.expand(4.0).contains(p) {
        None
    } else if on(p.x, r.left()) {
        Some(Grip::Edge(-1, 0))
    } else if on(p.x, r.right()) {
        Some(Grip::Edge(1, 0))
    } else if on(p.y, r.top()) {
        Some(Grip::Edge(0, -1))
    } else if on(p.y, r.bottom()) {
        Some(Grip::Edge(0, 1))
    } else {
        None
    }
}

/// Draws the diagram and its panels and handles the pointer and keys.
fn draw(
    app: &mut App,
    ui: &mut Ui,
    index: usize,
    view: &mut View,
    side: &mut side::Side,
    after: &mut Vec<i32>,
) -> Change {
    let t = app.theme;
    let colors = app.settings.colors;
    let tab_id = app.tabs[index].id;
    let can_edit = !app.tabs[index].view.read_only;
    let full = ui.available_rect_before_wrap();
    ui.allocate_rect(full, Sense::hover());
    let painter = ui.painter_at(full);
    let rgba = |c: Color32| c.to_srgba_unmultiplied();
    let (drawn, back) = if side.white {
        ([[0, 0, 0, 255], [255; 4]], Color32::WHITE)
    } else {
        ([rgba(colors.fg), rgba(colors.bg)], colors.bg)
    };
    painter.rect_filled(full, 0.0, back);
    let header = Rect::from_min_size(full.min, vec2(full.width(), 30.0));
    painter.rect_filled(header, 0.0, t.bg);
    painter.line_segment(
        [header.left_bottom(), header.right_bottom()],
        Stroke::new(1.0, t.line),
    );
    let mut area = Rect::from_min_max(pos2(full.left(), header.bottom()), full.max);
    let mut change = Change::None;
    let read = view.diagram.is_ok();
    if !side.hidden && read && full.width() > 360.0 {
        let w = side.width.min(full.width() - 160.0);
        let r = Rect::from_min_max(pos2(area.right() - w, area.top()), area.max);
        area.max.x = r.min.x;
        let look = side::Look {
            theme: &t,
            colors: drawn,
            back,
            can_edit,
            tab: tab_id,
        };
        change = side::show(ui, side, view, r, &look);
    }
    view.area = area;
    if view.fit && area.width() > 10.0 {
        view.fit_now();
    }
    toolbar(ui, header, view, side, can_edit, after, &t);
    if let Err(e) = &view.diagram {
        painter.text(
            area.center(),
            egui::Align2::CENTER_CENTER,
            format!("This diagram could not be read: {e}\nUse Open as Text to fix its XML."),
            FontId::proportional(14.0),
            t.dim_text,
        );
        return change;
    }

    let resp = ui.interact(
        area,
        ui.scope_id().with(("umlet", tab_id)),
        Sense::click_and_drag(),
    );
    let clip = painter.with_clip_rect(area);
    let (pointer, shift, ctrl) = ui.input(|i| {
        (
            i.pointer.hover_pos(),
            i.modifiers.shift,
            i.modifiers.command || i.modifiers.ctrl,
        )
    });
    let over = pointer.filter(|p| area.contains(*p));
    if let Some(p) = over {
        view.pointer = Some(view.at().back(p));
    }

    // --- pointer: drags -------------------------------------------------
    crate::autoscroll::taken(&resp);
    if resp.drag_started_by(egui::PointerButton::Middle)
        || resp.drag_started_by(egui::PointerButton::Secondary)
    {
        view.drag = Some(Drag::Pan);
    } else if resp.drag_started_by(egui::PointerButton::Primary) {
        let origin = ui
            .input(|i| i.pointer.press_origin())
            .or(pointer)
            .unwrap_or(area.center());
        view.drag = Some(take_hold(view, origin, shift, ctrl, can_edit));
    }
    if resp.dragged() {
        let now = pointer.map(|p| view.at().back(p));
        drag(view, now, resp.drag_delta(), !shift);
    }
    if resp.drag_stopped() && let_go(view) {
        change = Change::Done;
    }
    if view.drag.is_some() && ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape)) {
        // as the document still has it
        view.drag = None;
        view.revision = u64::MAX;
        ui.ctx().request_repaint();
    }
    // an element out of the palette
    if let Some((elements, from)) = side.placing.clone() {
        let by = over.map(|p| edit::offset(from, view.at().back(p)));
        if ui.input(|i| i.pointer.any_down()) {
            if let Some(by) = by {
                let mut d = Diagram::default();
                d.insert(&elements, by);
                let look = nex_umlet::Look {
                    ink: drawn[0],
                    paper: drawn[1],
                    ..nex_umlet::Look::PRINT
                };
                // (drawn on top of the rest, below)
                let layers = nex_umlet::export::layers(&d, &look);
                let above = ui
                    .ctx()
                    .layer_painter(egui::LayerId::new(
                        egui::Order::Tooltip,
                        ui.scope_id().with("umlet_placing"),
                    ))
                    .with_clip_rect(area);
                paint::draw(&above, view.at(), &layers);
            }
            ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
        } else {
            side.placing = None;
            if let Some(by) = by {
                if view.insert(&elements, by) {
                    change = Change::Done;
                }
            }
        }
    }

    // --- pointer: clicks ------------------------------------------------
    if resp.clicked() || resp.secondary_clicked() || resp.double_clicked() {
        ui.memory_mut(|m| {
            if let Some(id) = m.focused() {
                m.surrender_focus(id);
            }
        });
        if let Some(p) = resp.interact_pointer_pos().or(pointer) {
            let hit = hit(view, p);
            if resp.double_clicked() {
                if hit.is_some() && can_edit && duplicate(view) {
                    change = Change::Done;
                }
            } else {
                click(view, hit, shift || ctrl, resp.secondary_clicked());
            }
        }
    }
    let mut set: Option<(&str, Option<String>)> = None;
    resp.context_menu(|ui| menu(ui, view, can_edit, after, &mut set));
    if let Some((key, value)) = set {
        if side::set(view, key, value.as_deref()) {
            change = Change::Done;
        }
    }

    // --- pointer: wheel and pinch ---------------------------------------
    if resp.hovered() {
        let (scroll, pinch) = ui.input(|i| (i.smooth_scroll_delta, i.zoom_delta()));
        let factor = if ctrl && scroll.y != 0.0 {
            (scroll.y / 200.0).exp()
        } else {
            pinch
        };
        if factor != 1.0 {
            let at = pointer.unwrap_or(area.center());
            view.zoom_about(view.zoom * factor, at);
        } else if !ctrl && scroll != Vec2::ZERO {
            view.pan += scroll;
        }
    }

    // --- drawing --------------------------------------------------------
    grid(
        &clip,
        view,
        if side.white {
            Color32::BLACK
        } else {
            colors.fg
        },
    );
    let at = view.at();
    if let Ok(d) = &view.diagram {
        paint::draw(&clip, at, view.drawing.of(d, drawn));
        for i in &view.selected {
            let Some(e) = d.elements.get(*i) else {
                continue;
            };
            let accent = Stroke::new(1.5, t.accent);
            if e.is_relation() {
                let points: Vec<Pos2> = relation::points(e).iter().map(|p| at.pos(*p)).collect();
                let c = t.accent.gamma_multiply(0.45);
                clip.add(egui::Shape::line(points, Stroke::new(3.0, c)));
            } else {
                clip.rect_stroke(
                    at.rect(&e.rect).expand(1.0),
                    0.0,
                    accent,
                    egui::StrokeKind::Outside,
                );
            }
        }
        // what the end of a relation would hold on to
        if let Some(Drag::Bend { k, points, .. }) = &view.drag {
            if *k == 0 || k + 1 == points.len() {
                for e in d.elements.iter().filter(|e| !e.is_relation()) {
                    if edit::on_border(&e.rect, points[*k]) {
                        clip.rect_stroke(
                            at.rect(&e.rect),
                            0.0,
                            Stroke::new(3.0, t.accent.gamma_multiply(0.5)),
                            egui::StrokeKind::Middle,
                        );
                    }
                }
            }
        }
        if d.elements.is_empty() && side.placing.is_none() {
            let tip = if side.hidden {
                "Show the panels to add elements"
            } else {
                "Double-click an element of the palette to add it, or drag it here"
            };
            clip.text(
                area.center(),
                egui::Align2::CENTER_CENTER,
                tip,
                FontId::proportional(14.0),
                if side.white {
                    Color32::GRAY
                } else {
                    t.dim_text
                },
            );
        }
    }
    let held = grips(view);
    if can_edit {
        for (g, p) in &held {
            let ring = Stroke::new(1.5, t.accent);
            match g {
                Grip::Point(_) => {
                    clip.circle(*p, 5.0, back, ring);
                }
                _ => {
                    let r = Rect::from_center_size(*p, Vec2::splat(7.0));
                    clip.rect(r, 0.0, back, ring, egui::StrokeKind::Middle);
                }
            }
        }
    }
    if let Some(Drag::Lasso { from, to, .. }) = &view.drag {
        clip.rect(
            Rect::from_two_pos(at.pos(*from), at.pos(*to)),
            0.0,
            t.accent.gamma_multiply(0.12),
            Stroke::new(1.0, t.accent),
            egui::StrokeKind::Inside,
        );
    }

    // --- keys -----------------------------------------------------------
    let focused = Some(index) == active_index(app) && !app.palette.open;
    if focused && ui.memory(|m| m.focused().is_none()) {
        let k = keys(ui, view, can_edit, after, tab_id);
        if k != Change::None {
            change = k;
        }
        if let Some(back) = undo_key(ui) {
            // the document's undo history is the diagram's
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
        ui.ctx()
            .set_cursor_icon(cursor(view, &held, over, can_edit));
    }
    change
}

fn hit(view: &View, p: Pos2) -> Option<usize> {
    let d = view.diagram.as_ref().ok()?;
    edit::hit(d, view.at().back(p), f64::from(REACH / view.zoom))
}

/// Whether something selected is in a group.
fn grouped(view: &View) -> bool {
    view.diagram.as_ref().is_ok_and(|d| {
        let mut e = view.selected.iter().filter_map(|i| d.elements.get(*i));
        e.any(|e| e.group().is_some())
    })
}

/// Selects what was clicked, with its group.
fn click(view: &mut View, hit: Option<usize>, more: bool, menu: bool) {
    let Ok(d) = &view.diagram else {
        return;
    };
    match hit {
        // the menu of a selection leaves it as it is
        Some(i) if menu && view.selected.contains(&i) => {}
        Some(i) => {
            let group = d.grouped(i);
            if !more {
                view.selected = group;
            } else if view.selected.contains(&i) {
                view.selected.retain(|s| !group.contains(s));
            } else {
                view.selected.extend(group);
                view.selected.sort_unstable();
                view.selected.dedup();
            }
        }
        None if more => {}
        None => view.selected.clear(),
    }
}

/// What a drag that starts at `origin` does.
fn take_hold(view: &mut View, origin: Pos2, shift: bool, ctrl: bool, can_edit: bool) -> Drag {
    let from = view.at().back(origin);
    let grip = grip_at(view, &grips(view), origin).filter(|_| can_edit);
    let hit = hit(view, origin);
    if grip.is_none() {
        match hit {
            Some(i) if !view.selected.contains(&i) => click(view, Some(i), ctrl, false),
            None if ctrl || shift => {
                return Drag::Lasso {
                    from,
                    to: from,
                    keep: if ctrl {
                        std::mem::take(&mut view.selected)
                    } else {
                        Vec::new()
                    },
                };
            }
            None => return Drag::Pan,
            _ => {}
        }
    }
    let (Ok(d), true) = (&view.diagram, can_edit) else {
        return Drag::Pan;
    };
    let held = || edit::Held::new(d, &view.selected);
    if let Some(Grip::Edge(x, y)) = grip {
        return Drag::Resize {
            held: held(),
            side: (x, y),
            from,
        };
    }
    if let ([relation], false) = (&view.selected[..], grip == Some(Grip::Whole)) {
        let e = &d.elements[*relation];
        if e.is_relation() {
            let mut points = relation::points(e);
            let k = match grip {
                Some(Grip::Point(k)) => k,
                _ => {
                    // a new bend, where the line was taken
                    let k = relation::nearest(&points, from).1 + 1;
                    points.insert(k.min(points.len()), snap_pt(from));
                    k
                }
            };
            return Drag::Bend {
                relation: *relation,
                k,
                points,
            };
        }
    }
    Drag::Move {
        held: held(),
        from,
        by: pt(0.0, 0.0),
    }
}

/// The pointer is at `now`.
fn drag(view: &mut View, now: Option<Pt>, delta: Vec2, stick: bool) {
    let Some(mut drag) = view.drag.take() else {
        return;
    };
    match (&mut drag, now) {
        (Drag::Pan, _) => view.pan += delta,
        (Drag::Move { held, from, by }, Some(now)) => {
            *by = edit::offset(*from, now);
            let by = *by;
            if let Some(d) = view.edit() {
                held.apply(d, stick, |e| e.rect.moved(by));
            }
        }
        (Drag::Resize { held, side, from }, Some(now)) => {
            let by = pt(now.x - from.x, now.y - from.y);
            if let Some(d) = view.edit() {
                held.apply(d, stick, |e| edit::resized(&e.rect, *side, by));
            }
        }
        (
            Drag::Bend {
                relation,
                k,
                points,
            },
            Some(now),
        ) => {
            points[*k] = snap_pt(now);
            if let Some(d) = view.edit() {
                relation::set_points(&mut d.elements[*relation], points);
            }
        }
        (Drag::Lasso { from, to, keep }, Some(now)) => {
            *to = now;
            if let (Ok(d), Some(r)) = (&view.diagram, nex_umlet::Rect::around([*from, now])) {
                let inside =
                    (0..d.elements.len()).filter(|i| r.contains_rect(&d.elements[*i].rect));
                view.selected = edit::with_groups(d, inside.chain(keep.iter().copied()));
            }
        }
        _ => {}
    }
    view.drag = Some(drag);
}

/// The drag ends. Returns whether it changed the diagram.
fn let_go(view: &mut View) -> bool {
    match view.drag.take() {
        Some(Drag::Move { by, .. }) => by != pt(0.0, 0.0),
        Some(Drag::Resize { held, .. }) => view.diagram.as_ref().is_ok_and(|d| {
            held.start
                .iter()
                .any(|(i, e)| d.elements[*i].rect != e.rect)
        }),
        Some(Drag::Bend {
            relation,
            k,
            mut points,
        }) => {
            edit::straighten(&mut points, k);
            view.edit().is_some_and(|d| {
                relation::set_points(&mut d.elements[relation], &points);
                true
            })
        }
        _ => false,
    }
}

fn cursor(
    view: &View,
    grips: &[(Grip, Pos2)],
    over: Option<Pos2>,
    can_edit: bool,
) -> egui::CursorIcon {
    use egui::CursorIcon as C;
    let edge = |side: (i8, i8)| match side {
        (0, _) => C::ResizeVertical,
        (_, 0) => C::ResizeHorizontal,
        (x, y) if x == y => C::ResizeNwSe,
        _ => C::ResizeNeSw,
    };
    match &view.drag {
        Some(Drag::Pan) => C::Grabbing,
        Some(Drag::Move { .. }) => C::Move,
        Some(Drag::Resize { side, .. }) => edge(*side),
        Some(Drag::Bend { .. } | Drag::Lasso { .. }) => C::Crosshair,
        None => {
            let Some(p) = over else {
                return C::Default;
            };
            match grip_at(view, grips, p).filter(|_| can_edit) {
                Some(Grip::Edge(x, y)) => edge((x, y)),
                Some(Grip::Point(_)) => C::Crosshair,
                Some(Grip::Whole) => C::Move,
                None if hit(view, p).is_some() => C::PointingHand,
                None => C::Default,
            }
        }
    }
}

/// The dots elements snap to.
fn grid(p: &egui::Painter, view: &View, ink: Color32) {
    let mut step = GRID as f32;
    while step * view.zoom < 9.0 {
        step *= 2.0;
    }
    let s = step * view.zoom;
    let (area, origin) = (view.area, view.at().origin);
    let dot = ink.gamma_multiply(0.14);
    let first = |from: f32, origin: f32| origin + ((from - origin) / s).ceil() * s;
    let mut y = first(area.top(), origin.y);
    while y < area.bottom() {
        let mut x = first(area.left(), origin.x);
        while x < area.right() {
            p.rect_filled(
                Rect::from_center_size(pos2(x, y), Vec2::splat(1.0)),
                0.0,
                dot,
            );
            x += s;
        }
        y += s;
    }
}

fn toolbar(
    ui: &mut Ui,
    header: Rect,
    view: &mut View,
    side: &side::Side,
    can_edit: bool,
    after: &mut Vec<i32>,
    t: &crate::theme::Theme,
) {
    let mut hui = ui.new_child(egui::UiBuilder::new().max_rect(header.shrink2(vec2(8.0, 2.0))));
    hui.set_clip_rect(header.intersect(ui.clip_rect()));
    let read = view.diagram.is_ok();
    let n = view.selected.len();
    let tab_find = ui.scope_id().with("umlet_find");
    hui.horizontal_centered(|ui| {
        let some = read && can_edit && n > 0;
        for (label, tip, id, on) in [
            (
                "Group",
                "Group the selection: it moves together (G)",
                CMD_GROUP,
                some && n > 1,
            ),
            (
                "Ungroup",
                "Take the selection apart (U)",
                CMD_UNGROUP,
                some && grouped(view),
            ),
            ("Delete", "Delete the selection (Delete)", CMD_DELETE, some),
        ] {
            if ui
                .add_enabled(on, egui::Button::new(label))
                .on_hover_text(tip)
                .clicked()
            {
                after.push(id);
            }
        }
        ui.separator();
        ui.add_enabled_ui(read, |ui| {
            ui.menu_button("Export", |ui| export_menu(ui, after))
                .response
                .on_hover_text("Save the diagram as a drawing or a picture");
            after.extend(crate::redraw::button(ui, nex_redraw::Format::Umlet));
            if view.find.is_none()
                && ui
                    .button("Find")
                    .on_hover_text("Find text (Ctrl+F)")
                    .clicked()
            {
                after.push(CMD_FIND);
            }
        });
        if view.find.is_some() {
            find_field(ui, view, tab_find, t);
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            for (label, tip, id, on) in [
                (
                    "Open as Text",
                    "Show the diagram's XML in the editor",
                    CMD_AS_TEXT,
                    false,
                ),
                (
                    "Panels",
                    "The palettes and the properties",
                    CMD_PANELS,
                    !side.hidden,
                ),
                (
                    "White",
                    "Black on white, as it is exported and printed",
                    CMD_WHITE,
                    side.white,
                ),
                (
                    "Fit",
                    "Zoom to fit the diagram (Ctrl+0)",
                    CMD_ZOOM_FIT,
                    false,
                ),
            ] {
                if ui.selectable_label(on, label).on_hover_text(tip).clicked() {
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
                        .on_hover_text("Actual Size (Ctrl+1)")
                        .clicked()
                {
                    after.push(CMD_ZOOM_RESET);
                }
                if ui.button(label).on_hover_text(tip).clicked() {
                    after.push(id);
                }
            }
        });
    });
}

fn find_field(ui: &mut Ui, view: &mut View, id: egui::Id, t: &crate::theme::Theme) {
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
    let empty = find.text.is_empty();
    let found = match &view.diagram {
        Ok(d) if !empty => edit::find(d, &find.text).len(),
        _ => 0,
    };
    if resp.changed() && found > 0 {
        view.selected.clear();
        view.find_next(true);
    }
    if resp.lost_focus() && enter {
        view.find_next(!shift);
        resp.request_focus();
    }
    if !empty {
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

fn export_menu(ui: &mut Ui, after: &mut Vec<i32>) {
    for (i, f) in Format::ALL.iter().enumerate() {
        let label = format!("{} (.{})...", f.name(), f.extension());
        if ui.button(label).clicked() {
            after.push(CMD_EXPORT + i as i32);
            ui.close();
        }
    }
    ui.separator();
    if ui.button("Copy as Picture").clicked() {
        after.push(CMD_COPY_IMAGE);
        ui.close();
    }
}

fn menu(
    ui: &mut Ui,
    view: &View,
    can_edit: bool,
    after: &mut Vec<i32>,
    set: &mut Option<(&str, Option<String>)>,
) {
    use crate::resources::cmd::IDM_EDIT_PASTE;
    let n = view.selected.len();
    let mut entry = |ui: &mut Ui, on: bool, label: &str, id: i32| {
        if ui.add_enabled(on, egui::Button::new(label)).clicked() {
            after.push(id);
            ui.close();
        }
    };
    let some = can_edit && n > 0;
    if n > 0 {
        ui.add_enabled_ui(some, |ui| {
            for (label, key) in [("Foreground Colour", "fg"), ("Background Colour", "bg")] {
                ui.menu_button(label, |ui| {
                    if let Some(c) = side::colors(ui) {
                        *set = Some((key, c));
                    }
                });
            }
        });
        ui.separator();
        entry(ui, some && n > 1, "Group (G)", CMD_GROUP);
        entry(ui, some && grouped(view), "Ungroup (U)", CMD_UNGROUP);
        ui.add_enabled_ui(some && n > 1, |ui| {
            ui.menu_button("Align", |ui| {
                for (i, (name, _)) in LINES.iter().enumerate() {
                    entry(ui, true, name, CMD_LINE_UP + i as i32);
                }
            });
        });
        entry(ui, some, "Bring to Front", CMD_FRONT);
        entry(ui, some, "Send to Back", CMD_BACK);
        entry(ui, true, "Add to My Palette", CMD_TO_PALETTE);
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
    }
    ui.separator();
    entry(ui, true, "Copy as Picture", CMD_COPY_IMAGE);
    ui.menu_button("Export", |ui| export_menu(ui, after));
    after.extend(crate::redraw::button(ui, nex_redraw::Format::Umlet));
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

fn keys(ui: &Ui, view: &mut View, can_edit: bool, after: &mut Vec<i32>, tab: u64) -> Change {
    let mut text = None;
    let mut nudge = pt(0.0, 0.0);
    let mut type_in = false;
    ui.input_mut(|i| {
        i.events.retain(|e| match e {
            egui::Event::Copy => {
                after.push(CMD_COPY);
                false
            }
            egui::Event::Cut => {
                if can_edit {
                    after.push(CMD_CUT);
                }
                false
            }
            egui::Event::Paste(t) => {
                text = Some(t.clone());
                false
            }
            _ => true,
        });
        const CTRL: Modifiers = Modifiers::COMMAND;
        const NONE: Modifiers = Modifiers::NONE;
        for (m, key, id, edits) in [
            (NONE, Key::Delete, CMD_DELETE, true),
            (NONE, Key::Backspace, CMD_DELETE, true),
            (NONE, Key::G, CMD_GROUP, true),
            (NONE, Key::U, CMD_UNGROUP, true),
            (CTRL, Key::A, CMD_SELECT_ALL, false),
            (CTRL, Key::D, CMD_DUPLICATE, true),
            (CTRL, Key::Plus, CMD_ZOOM_IN, false),
            (CTRL, Key::Equals, CMD_ZOOM_IN, false),
            (CTRL, Key::Minus, CMD_ZOOM_OUT, false),
            (CTRL, Key::Num0, CMD_ZOOM_FIT, false),
            (CTRL, Key::Num1, CMD_ZOOM_RESET, false),
        ] {
            if (can_edit || !edits) && i.consume_key(m, key) {
                after.push(id);
            }
        }
        if i.consume_key(NONE, Key::Escape) {
            view.selected.clear();
        }
        if i.consume_key(NONE, Key::Enter) {
            type_in = true;
        }
        for (key, x, y) in [
            (Key::ArrowLeft, -GRID, 0.0),
            (Key::ArrowRight, GRID, 0.0),
            (Key::ArrowUp, 0.0, -GRID),
            (Key::ArrowDown, 0.0, GRID),
        ] {
            if i.consume_key(NONE, key) {
                nudge = pt(nudge.x + x, nudge.y + y);
            }
        }
    });
    if type_in && can_edit {
        // the text of the selected element, the caret at its end
        let id = side::text_id(tab);
        let len = match (&view.diagram, &view.selected[..]) {
            (Ok(d), [i]) => d.elements[*i].text.chars().count(),
            _ => 0,
        };
        side::put_caret(ui.ctx(), id, len);
        ui.memory_mut(|m| m.request_focus(id));
    }
    if !can_edit {
        return Change::None;
    }
    if let Some(text) = text {
        let elements = pasted(&text);
        let corner = elements
            .iter()
            .map(|e| e.rect)
            .reduce(|a, b| a.union(&b))
            .map_or(pt(0.0, 0.0), |r| pt(r.x, r.y));
        let to = view
            .pointer
            .unwrap_or_else(|| view.at().back(view.area.center()));
        if view.insert(&elements, edit::offset(corner, to)) {
            return Change::Done;
        }
    }
    if nudge != pt(0.0, 0.0) && !view.selected.is_empty() {
        let ids = view.selected.clone();
        if let Some(d) = view.edit() {
            edit::Held::new(d, &ids).apply(d, true, |e| e.rect.moved(nudge));
            return Change::Done;
        }
    }
    Change::None
}
