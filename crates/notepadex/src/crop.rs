//! The frame that is drawn over a picture (crate::image_view) or a page of a
//! PDF (crate::pdf_view) to crop it: dragged anew anywhere, moved by its
//! middle, resized by its sides and corners, in any shape or in a fixed one.
//! What is outside of it is darkened.

use egui::{pos2, vec2, Color32, Key, Modifiers, Pos2, Rect, Sense, Stroke, StrokeKind, Ui, Vec2};

/// The shapes to choose from: width to height. The first is as the pointer
/// draws it, the second that of the whole.
const SHAPES: [(&str, Shape); 9] = [
    ("Free", Shape::Free),
    ("Original", Shape::Whole),
    ("1:1", Shape::Of(1.0, 1.0)),
    ("4:3", Shape::Of(4.0, 3.0)),
    ("3:4", Shape::Of(3.0, 4.0)),
    ("3:2", Shape::Of(3.0, 2.0)),
    ("2:3", Shape::Of(2.0, 3.0)),
    ("16:9", Shape::Of(16.0, 9.0)),
    ("9:16", Shape::Of(9.0, 16.0)),
];

#[derive(Clone, Copy, PartialEq, Debug)]
enum Shape {
    Free,
    Whole,
    Of(f32, f32),
}

/// What the pointer has hold of.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Grip {
    All,
    /// A side or a corner: -1, 0 or 1 across and down.
    Edge(i8, i8),
    /// Another frame, from where it was pressed.
    New,
}

/// The frame, in pixels of the picture or points of the page.
#[derive(Clone, Debug)]
pub struct Frame {
    pub rect: Rect,
    /// All of the picture or page.
    whole: Rect,
    shape: Shape,
    /// The least width and height.
    least: f32,
    /// It lies on whole numbers.
    snap: bool,
    held: Option<(Grip, Rect)>,
}

/// What a key asked for.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Pressed {
    Apply,
    Cancel,
}

impl Frame {
    /// Around all of something of `size`. `snap`: it has pixels.
    pub fn new(size: Vec2, snap: bool) -> Frame {
        let whole = Rect::from_min_size(Pos2::ZERO, size);
        Frame {
            rect: whole,
            whole,
            shape: Shape::Free,
            least: if snap {
                1.0
            } else {
                // (an SVG can be some units wide only)
                (size.min_elem() / 100.0).min(9.0)
            },
            snap,
            held: None,
        }
    }

    /// The size of the picture or page.
    pub fn size(&self) -> Vec2 {
        self.whole.size()
    }

    /// Takes over the shape that was chosen for `other`.
    pub fn shape_of(&mut self, other: &Frame) {
        self.shape = other.shape;
    }

    /// A new one where the pointer was pressed on something at `at`, which
    /// goes on being dragged.
    pub fn begin(&mut self, ui: &Ui, at: Rect) {
        if let Some(p) = ui.input(|i| i.pointer.press_origin()) {
            let p = self
                .whole
                .clamp(((p - at.min) / (at.size() / self.size())).to_pos2());
            self.held = Some((Grip::New, Rect::from_min_max(p, p)));
        }
    }

    /// Nothing would be cut off.
    pub fn is_whole(&self) -> bool {
        let far = (self.rect.min - self.whole.min).abs() + (self.rect.max - self.whole.max).abs();
        far.max_elem() < if self.snap { 0.5 } else { 0.01 }
    }

    /// Puts it at `to`, as far as that is inside.
    pub fn set(&mut self, to: Rect) {
        let r = to.intersect(self.whole);
        if r.width() >= self.least && r.height() >= self.least {
            self.rect = self.snapped(r);
        }
    }

    /// What is cut off at the left, the top, the right and the bottom.
    pub fn margins(&self) -> [f32; 4] {
        let (r, w) = (self.rect, self.whole);
        [
            r.left() - w.left(),
            r.top() - w.top(),
            w.right() - r.right(),
            w.bottom() - r.bottom(),
        ]
    }

    fn ratio(&self) -> Option<f32> {
        match self.shape {
            Shape::Free => None,
            Shape::Whole => Some(self.whole.aspect_ratio()),
            Shape::Of(w, h) => Some(w / h),
        }
    }

    fn snapped(&self, r: Rect) -> Rect {
        if !self.snap {
            return r;
        }
        let min = r
            .min
            .round()
            .clamp(self.whole.min, self.whole.max - vec2(1.0, 1.0));
        let size = r.size().round().max(vec2(1.0, 1.0));
        Rect::from_min_size(min, size.min(self.whole.max - min))
    }

    /// The frame from `from` towards `to`.
    fn spanned(&self, from: Pos2, to: Pos2) -> Rect {
        let by = to - from;
        let sign = vec2(
            if by.x < 0.0 { -1.0 } else { 1.0 },
            if by.y < 0.0 { -1.0 } else { 1.0 },
        );
        // how much there is that way
        let room =
            |sign: f32, at: f32, min: f32, max: f32| if sign < 0.0 { at - min } else { max - at };
        let w = self.whole;
        let room = vec2(
            room(sign.x, from.x, w.left(), w.right()),
            room(sign.y, from.y, w.top(), w.bottom()),
        );
        let mut size = by.abs().max(Vec2::splat(self.least));
        if let Some(k) = self.ratio() {
            let wide = size.x.max(size.y * k).min(room.x).min(room.y * k);
            size = vec2(wide, wide / k);
        }
        Rect::from_two_pos(from, from + size.min(room) * sign)
    }

    /// `old` with `grip` moved by `by`.
    fn moved(&self, old: Rect, grip: Grip, by: Vec2) -> Rect {
        let w = self.whole;
        let new = match grip {
            Grip::All => {
                let at = (old.min + by).clamp(w.min, w.max - old.size());
                Rect::from_min_size(at, old.size())
            }
            Grip::New => self.spanned(old.min, old.min + by),
            Grip::Edge(x, y) if x != 0 && y != 0 => {
                let corner = |x: i8, y: i8| {
                    pos2(
                        if x < 0 { old.left() } else { old.right() },
                        if y < 0 { old.top() } else { old.bottom() },
                    )
                };
                self.spanned(corner(-x, -y), corner(x, y) + by)
            }
            Grip::Edge(x, y) => {
                let mut r = old;
                match (x, y) {
                    (-1, _) => r.min.x = (r.min.x + by.x).clamp(w.left(), r.max.x - self.least),
                    (1, _) => r.max.x = (r.max.x + by.x).clamp(r.min.x + self.least, w.right()),
                    (_, -1) => r.min.y = (r.min.y + by.y).clamp(w.top(), r.max.y - self.least),
                    _ => r.max.y = (r.max.y + by.y).clamp(r.min.y + self.least, w.bottom()),
                }
                match self.ratio() {
                    Some(k) => self.shaped(r, k, x != 0, (x, y)),
                    None => r,
                }
            }
        };
        self.snapped(new)
    }

    /// `r` in the shape `k`. `by_width`: its height follows. `grip`: the
    /// side that is held, so that the one across from it stays.
    fn shaped(&self, r: Rect, k: f32, by_width: bool, grip: (i8, i8)) -> Rect {
        let c = r.center();
        let w = self.whole;
        // the other two sides move as much as each other
        let across = 2.0 * (c.x - w.left()).min(w.right() - c.x);
        let down = 2.0 * (c.y - w.top()).min(w.bottom() - c.y);
        let size = match by_width {
            true => {
                let high = (r.width() / k).min(down);
                vec2(high * k, high)
            }
            false => {
                let wide = (r.height() * k).min(across);
                vec2(wide, wide / k)
            }
        };
        let at = |grip: i8, min: f32, max: f32, size: f32| match grip {
            -1 => max - size,
            1 => min,
            _ => (min + max - size) / 2.0,
        };
        let min = pos2(
            at(grip.0, r.left(), r.right(), size.x),
            at(grip.1, r.top(), r.bottom(), size.y),
        );
        Rect::from_min_size(min, size)
    }

    /// The largest frame of the chosen shape in the one there is.
    fn take_shape(&mut self) {
        let Some(k) = self.ratio() else {
            return;
        };
        let have = self.rect.size();
        let wide = have.x.min(have.y * k);
        let new = Rect::from_center_size(self.rect.center(), vec2(wide, wide / k));
        self.rect = self.snapped(new);
    }

    /// The choice of a shape, and the size as numbers. `unit` goes after
    /// them.
    pub fn tools(&mut self, ui: &mut Ui, unit: &str) {
        let name = |s: Shape| SHAPES.iter().find(|k| k.1 == s).map_or("Free", |k| k.0);
        let label = crate::said!("Shape: {}", name(self.shape));
        let menu = ui.menu_button(label, |ui| {
            for (name, shape) in SHAPES {
                if ui.radio(self.shape == shape, name).clicked() {
                    self.shape = shape;
                    self.take_shape();
                    ui.close();
                }
            }
        });
        menu.response
            .on_hover_text("Keep the width and height of the frame in proportion");
        let mut size = self.rect.size();
        let digits = if self.snap { 0 } else { 1 };
        for (n, tip) in [(0, "Width"), (1, "Height")] {
            if n == 1 {
                ui.label("×");
            }
            let most = self.whole.size()[n];
            let field = egui::DragValue::new(&mut size[n])
                .range(self.least..=most)
                .max_decimals(digits)
                .suffix(unit);
            let field = ui.add(field).on_hover_text(tip);
            field.widget_info(|| {
                let mut info = egui::WidgetInfo::labeled(egui::Role::SpinButton, true, tip);
                info.value = Some(f64::from(self.rect.size()[n]));
                info
            });
            if field.changed() {
                self.resize(n, size[n]);
            }
        }
    }

    /// Gives it a width (`n` is 0) or a height (1). The other one follows in
    /// a fixed shape. It stays where it is while there is room.
    fn resize(&mut self, n: usize, to: f32) {
        let whole = self.whole.size();
        let mut size = self.rect.size();
        size[n] = to.clamp(self.least, whole[n]);
        if let Some(k) = self.ratio() {
            let wide = if n == 0 { size.x } else { size.y * k };
            let wide = wide.min(whole.x).min(whole.y * k);
            size = vec2(wide, wide / k);
        }
        let min = self.rect.min.min(self.whole.max - size);
        self.rect = self.snapped(Rect::from_min_size(min, size));
    }

    /// Enter, Esc and the arrow keys.
    pub fn keys(&mut self, i: &mut egui::InputState) -> Option<Pressed> {
        if i.consume_key(Modifiers::NONE, Key::Enter) {
            return Some(Pressed::Apply);
        }
        if i.consume_key(Modifiers::NONE, Key::Escape) {
            return Some(Pressed::Cancel);
        }
        if self.is_whole() {
            return None;
        }
        // (without Shift last: it takes the keys with Shift too)
        for (modifiers, far) in [(Modifiers::SHIFT, 10.0), (Modifiers::NONE, 1.0)] {
            for (key, dir) in [
                (Key::ArrowLeft, vec2(-1.0, 0.0)),
                (Key::ArrowRight, vec2(1.0, 0.0)),
                (Key::ArrowUp, vec2(0.0, -1.0)),
                (Key::ArrowDown, vec2(0.0, 1.0)),
            ] {
                let times = i.count_and_consume_key(modifiers, key) as f32;
                if times > 0.0 {
                    self.rect = self.moved(self.rect, Grip::All, dir * far * times);
                }
            }
        }
        None
    }

    /// Draws it over the picture or page, which is at `at`, and follows the
    /// pointer. Returns the response of what is below the handles: that has
    /// the keyboard.
    pub fn show(&mut self, ui: &mut Ui, id: egui::Id, at: Rect) -> egui::Response {
        let clip = ui.clip_rect();
        let scale = at.size() / self.whole.size();
        let to_screen = |r: Rect| {
            Rect::from_min_max(
                at.min + r.min.to_vec2() * scale,
                at.min + r.max.to_vec2() * scale,
            )
        };
        let shown = to_screen(self.rect);
        let body = ui.interact(at.intersect(clip), id, Sense::click_and_drag());
        body.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Image, true, "Crop frame"));
        if body.has_focus() {
            // the arrow keys move the frame, not the keyboard
            let filter = egui::EventFilter {
                horizontal_arrows: true,
                vertical_arrows: true,
                escape: true,
                ..Default::default()
            };
            ui.memory_mut(|m| m.set_focus_lock_filter(id, filter));
        }
        let inside = |p: Pos2| shown.contains(p) && !self.is_whole();
        let mut icon = None;
        if let Some(p) = body.hover_pos() {
            icon = Some(match inside(p) {
                true => egui::CursorIcon::Move,
                false => egui::CursorIcon::Crosshair,
            });
        }
        if body.clicked() || body.drag_started() {
            body.request_focus();
        }
        if body.drag_started() {
            if let Some(p) = ui.input(|i| i.pointer.press_origin()) {
                self.held = Some(match inside(p) {
                    true => (Grip::All, self.rect),
                    false => {
                        let p = self.whole.clamp(((p - at.min) / scale).to_pos2());
                        (Grip::New, Rect::from_min_max(p, p))
                    }
                });
            }
        }
        self.follow(ui, &body, scale);

        // the handles, over the sides first and the corners last
        let c = shown.center();
        let (xs, ys) = (
            [shown.left(), c.x, shown.right()],
            [shown.top(), c.y, shown.bottom()],
        );
        let mut handles = Vec::new();
        for corner in [false, true] {
            for y in -1..=1i8 {
                for x in -1..=1i8 {
                    if (x == 0 && y == 0) || corner != (x != 0 && y != 0) {
                        continue;
                    }
                    let p = pos2(xs[(x + 1) as usize], ys[(y + 1) as usize]);
                    // a side can be taken anywhere
                    let area = match (x, y) {
                        (0, _) => vec2((shown.width() - 14.0).max(8.0), 12.0),
                        (_, 0) => vec2(12.0, (shown.height() - 14.0).max(8.0)),
                        _ => vec2(16.0, 16.0),
                    };
                    let place = Rect::from_center_size(p, area).intersect(clip);
                    handles.push(p);
                    if !place.is_positive() {
                        continue;
                    }
                    let resp = ui.interact(place, id.with((x, y)), Sense::drag());
                    if resp.drag_started() {
                        self.held = Some((Grip::Edge(x, y), self.rect));
                        body.request_focus();
                    }
                    if resp.hovered() || resp.dragged() {
                        icon = Some(match (x, y) {
                            (0, _) => egui::CursorIcon::ResizeVertical,
                            (_, 0) => egui::CursorIcon::ResizeHorizontal,
                            _ if x == y => egui::CursorIcon::ResizeNwSe,
                            _ => egui::CursorIcon::ResizeNeSw,
                        });
                    }
                    self.follow(ui, &resp, scale);
                }
            }
        }
        if let Some(icon) = icon {
            ui.ctx().set_cursor_icon(icon);
        }
        self.paint(ui, at, to_screen(self.rect), &handles);
        body
    }

    fn follow(&mut self, ui: &Ui, resp: &egui::Response, scale: Vec2) {
        if resp.dragged() {
            let press = ui.input(|i| i.pointer.press_origin());
            if let (Some((grip, old)), Some(from), Some(to)) =
                (self.held, press, resp.interact_pointer_pos())
            {
                let by = to - from;
                // (a click that shook a little is no frame)
                if grip != Grip::New || by.abs().max_elem() > 3.0 {
                    self.rect = self.moved(old, grip, by / scale);
                }
            }
        }
        if resp.drag_stopped() {
            self.held = None;
        }
    }

    fn paint(&self, ui: &Ui, at: Rect, frame: Rect, handles: &[Pos2]) {
        let p = ui.painter();
        let dark = Color32::from_black_alpha(130);
        let (l, r) = (at.x_range().min, at.x_range().max);
        for part in [
            Rect::from_min_max(at.min, pos2(r, frame.top())),
            Rect::from_min_max(pos2(l, frame.bottom()), at.max),
            Rect::from_min_max(pos2(l, frame.top()), frame.left_bottom()),
            Rect::from_min_max(frame.right_top(), pos2(r, frame.bottom())),
        ] {
            if part.is_positive() {
                p.rect_filled(part, 0.0, dark);
            }
        }
        // thirds, while it moves
        if self.held.is_some() {
            let faint = Stroke::new(1.0, Color32::from_white_alpha(90));
            for n in [1.0, 2.0] {
                let (x, y) = (
                    frame.left() + frame.width() * n / 3.0,
                    frame.top() + frame.height() * n / 3.0,
                );
                p.vline(x, frame.y_range(), faint);
                p.hline(frame.x_range(), y, faint);
            }
        }
        // seen on dark and on light
        let black = Stroke::new(3.0, Color32::from_black_alpha(120));
        p.rect_stroke(frame, 0.0, black, StrokeKind::Middle);
        let white = Stroke::new(1.0, Color32::WHITE);
        p.rect_stroke(frame, 0.0, white, StrokeKind::Middle);
        // (on a small one they would hide it)
        let few = frame.width().min(frame.height()) < 40.0;
        for h in handles.iter().skip(if few { 4 } else { 0 }) {
            p.rect(
                Rect::from_center_size(*h, Vec2::splat(9.0)),
                1.0,
                Color32::WHITE,
                Stroke::new(1.0, Color32::from_rgb(0, 100, 220)),
                StrokeKind::Inside,
            );
        }
    }
}

/// Where in a picture something is: all but the edges that have one colour,
/// that of its corners. None: it is all alike.
pub fn content(image: &egui::ColorImage) -> Option<Rect> {
    let [w, h] = image.resolution();
    let pixels = image.pixels();
    if w == 0 || h == 0 || pixels.len() < w * h {
        return None;
    }
    let ground = pixels[0];
    // (as a JPEG blurs it)
    let other = |x: usize, y: usize| {
        let c = pixels[y * w + x].to_array();
        c.iter()
            .zip(ground.to_array())
            .any(|(a, b)| a.abs_diff(b) > 12)
    };
    let row = |y: &usize| (0..w).any(|x| other(x, *y));
    let top = (0..h).find(row)?;
    let bottom = (top..h).rfind(row)?;
    let column = |x: &usize| (top..=bottom).any(|y| other(*x, y));
    let left = (0..w).find(column)?;
    let right = (left..w).rfind(column)?;
    Some(Rect::from_min_max(
        pos2(left as f32, top as f32),
        pos2(right as f32 + 1.0, bottom as f32 + 1.0),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(x: f32, y: f32, w: f32, h: f32) -> Rect {
        Rect::from_min_size(pos2(x, y), vec2(w, h))
    }

    #[test]
    fn it_stays_inside_and_on_pixels() {
        let mut f = Frame::new(vec2(200.0, 100.0), true);
        assert!(f.is_whole());
        let old = rect(50.0, 20.0, 40.0, 30.0);
        for (grip, by, want) in [
            (Grip::All, vec2(10.4, -3.0), rect(60.0, 17.0, 40.0, 30.0)),
            (Grip::All, vec2(900.0, 900.0), rect(160.0, 70.0, 40.0, 30.0)),
            (
                Grip::Edge(1, 0),
                vec2(500.0, 9.0),
                rect(50.0, 20.0, 150.0, 30.0),
            ),
            (
                Grip::Edge(-1, 0),
                vec2(500.0, 9.0),
                rect(89.0, 20.0, 1.0, 30.0),
            ),
            (
                Grip::Edge(1, 1),
                vec2(10.0, 10.0),
                rect(50.0, 20.0, 50.0, 40.0),
            ),
            // past the corner across from it
            (
                Grip::Edge(1, 1),
                vec2(-60.0, 10.0),
                rect(30.0, 20.0, 20.0, 40.0),
            ),
            (Grip::New, vec2(-500.0, 5.0), rect(0.0, 20.0, 50.0, 5.0)),
        ] {
            assert_eq!(f.moved(old, grip, by), want, "{grip:?} {by:?}");
        }
        f.set(rect(-10.0, 10.0, 60.0, 500.0));
        assert_eq!(f.rect, rect(0.0, 10.0, 50.0, 90.0));
        assert_eq!(f.margins(), [0.0, 10.0, 150.0, 0.0]);
        f.set(rect(300.0, 300.0, 10.0, 10.0));
        assert_eq!(f.rect, rect(0.0, 10.0, 50.0, 90.0));
    }

    #[test]
    fn a_shape_is_kept() {
        let mut f = Frame::new(vec2(200.0, 100.0), true);
        f.shape = Shape::Of(1.0, 1.0);
        f.take_shape();
        assert_eq!(f.rect, rect(50.0, 0.0, 100.0, 100.0));
        let old = rect(50.0, 20.0, 40.0, 40.0);
        for grip in [
            Grip::New,
            Grip::Edge(1, 1),
            Grip::Edge(-1, 1),
            Grip::Edge(1, -1),
            Grip::Edge(1, 0),
            Grip::Edge(-1, 0),
            Grip::Edge(0, 1),
            Grip::Edge(0, -1),
        ] {
            for by in [vec2(7.0, 3.0), vec2(-90.0, 30.0), vec2(500.0, 500.0)] {
                let r = f.moved(old, grip, by);
                assert!(
                    (r.width() - r.height()).abs() <= 1.0,
                    "{grip:?} {by:?} {r:?}"
                );
                assert!(f.whole.contains_rect(r), "{grip:?} {by:?} {r:?}");
            }
        }
        f.resize(0, 500.0);
        assert_eq!(f.rect.size(), vec2(100.0, 100.0));
        f.resize(1, 30.0);
        assert_eq!(f.rect.size(), vec2(30.0, 30.0));
    }

    #[test]
    fn what_is_in_a_picture_is_found() {
        let mut pixels = vec![Color32::WHITE; 20 * 10];
        assert!(content(&egui::ColorImage::new([20, 10], pixels.clone())).is_none());
        pixels[3 * 20 + 5] = Color32::BLACK;
        pixels[7 * 20 + 12] = Color32::RED;
        // nearly white
        pixels[9 * 20 + 19] = Color32::from_gray(250);
        let found = content(&egui::ColorImage::new([20, 10], pixels));
        assert_eq!(found, Some(rect(5.0, 3.0, 8.0, 5.0)));
    }
}
