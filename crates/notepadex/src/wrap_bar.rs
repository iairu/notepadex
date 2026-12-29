//! The bars of buttons above what is shown in place of the editor: PDF,
//! pictures, canvases, comparisons and others.
//!
//! What is on the left and what is on the right share a line while there is
//! room. In a narrower window the right part goes below the left one, and a
//! part that is still too wide goes on in as many lines as it takes: every
//! button stays in reach.
//!
//! The caller asks for the bar ([`Bar::new`]), paints its background on
//! [`Bar::rect`], and draws the rest below it. How high the bar is comes from
//! the pass before; when that turns out wrong, the frame is laid out once
//! more before it is seen.

use egui::{vec2, Align, Layout, Pos2, Rect, Ui, UiBuilder};

/// Free at the left and right end.
const SIDE: f32 = 8.0;
/// Between two lines.
const BETWEEN: f32 = 2.0;

/// What the last pass found out.
#[derive(Clone, Copy, PartialEq, Default)]
struct Kept {
    /// By how much the bar is higher than one line.
    more: f32,
    /// The width of the right part, where it is one line.
    right: Option<f32>,
}

/// Where a part was drawn.
struct Part {
    /// How wide it is. Infinite when it takes several lines.
    width: f32,
    /// By how much it is higher than one line.
    more: f32,
}

pub struct Bar {
    /// All of the bar.
    pub rect: Rect,
    id: egui::Id,
    kept: Kept,
    /// The height of a line, and what is above the first.
    line: f32,
    above: f32,
    left: Part,
    right: Option<Part>,
}

impl Bar {
    /// A bar `width` wide at `min`. One line of it is `height` high, `above`
    /// of that free above the buttons and as much below.
    pub fn new(
        ui: &Ui,
        salt: impl std::hash::Hash + std::fmt::Debug,
        min: Pos2,
        width: f32,
        height: f32,
        above: f32,
    ) -> Bar {
        // (of this `Ui`: two views can show one document, each as wide as it is)
        let id = ui.unique_id().with(("wrap_bar", salt));
        let kept: Kept = ui.data(|d| d.get_temp(id)).unwrap_or_default();
        Bar {
            rect: Rect::from_min_size(min, vec2(width, height + kept.more)),
            id,
            kept,
            line: height - 2.0 * above,
            above,
            left: Part {
                width: 0.0,
                more: 0.0,
            },
            right: None,
        }
    }

    fn part<R>(
        &self,
        ui: &mut Ui,
        name: &str,
        down: f32,
        layout: Layout,
        add: impl FnOnce(&mut Ui) -> R,
    ) -> (Part, R) {
        let room = Rect::from_min_size(
            self.rect.min + vec2(SIDE, self.above + down),
            vec2((self.rect.width() - 2.0 * SIDE).max(1.0), self.line),
        );
        let mut ui = ui.new_child(
            UiBuilder::new()
                .id_salt(name)
                .max_rect(room)
                .layout(layout.with_main_wrap(true)),
        );
        ui.spacing_mut().item_spacing.y = BETWEEN;
        // a text is not broken into lines, only cut where a line ends
        ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Truncate);
        let r = add(&mut ui);
        let used = ui.min_rect();
        // (something a little higher than the line is still one line)
        let lines = used.bottom() > room.bottom() + self.line * 0.5;
        let part = Part {
            width: if lines { f32::INFINITY } else { used.width() },
            more: if lines {
                used.bottom() - room.bottom()
            } else {
                0.0
            },
        };
        (part, r)
    }

    /// The width that is left beside the left part.
    fn beside(&self, ui: &Ui) -> f32 {
        let gap = match self.left.width {
            0.0 => 0.0,
            _ => ui.spacing().item_spacing.x,
        };
        self.rect.width() - 2.0 * SIDE - self.left.width - gap
    }

    /// Draws the left part.
    pub fn left<R>(&mut self, ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> R {
        let layout = Layout::left_to_right(Align::Center);
        let (part, r) = self.part(ui, "left", 0.0, layout, add);
        self.left = part;
        r
    }

    /// Draws the right part, from its right end on. Call it after
    /// [`Bar::left`].
    pub fn right<R>(&mut self, ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> R {
        let fits = self.kept.right.is_none_or(|w| w <= self.beside(ui));
        let down = if fits { 0.0 } else { self.below() };
        let layout = Layout::right_to_left(Align::Center);
        let (part, r) = self.part(ui, "right", down, layout, add);
        self.right = Some(part);
        r
    }

    /// How far down the line below the left part is.
    fn below(&self) -> f32 {
        self.left.more + self.line + BETWEEN
    }

    /// Call it when all is drawn.
    pub fn done(self, ui: &Ui) {
        #[cfg(test)]
        remember(ui.ctx(), self.rect);
        let room = self.beside(ui);
        let more = match &self.right {
            Some(r) if r.width > room => self.below() + r.more,
            _ => self.left.more,
        };
        let now = Kept {
            more: more.round(),
            right: self.right.as_ref().map(|r| r.width),
        };
        if now == self.kept {
            return;
        }
        ui.data_mut(|d| d.insert_temp(self.id, now));
        let on_one = |k: &Kept| k.right.is_none_or(|w| w <= room);
        if now.more != self.kept.more || on_one(&now) != on_one(&self.kept) {
            ui.ctx().request_discard("a bar has other lines");
            // (when this was the last pass of the frame)
            ui.ctx().request_repaint();
        }
    }
}

/// The bars of the last frame, for the tests of the interface.
#[cfg(test)]
pub fn shown(ctx: &egui::Context) -> Vec<Rect> {
    let (_, bars): Shown = ctx.data(|d| d.get_temp(shown_id())).unwrap_or_default();
    bars
}

/// The pass they were drawn in, and where they are.
#[cfg(test)]
type Shown = (u64, Vec<Rect>);

#[cfg(test)]
fn shown_id() -> egui::Id {
    egui::Id::unique("wrap_bars_shown")
}

#[cfg(test)]
fn remember(ctx: &egui::Context, bar: Rect) {
    let pass = ctx.cumulative_pass_nr();
    let (of, mut bars): Shown = ctx.data(|d| d.get_temp(shown_id())).unwrap_or_default();
    if of != pass {
        bars.clear();
    }
    bars.push(bar);
    ctx.data_mut(|d| d.insert_temp(shown_id(), (pass, bars)));
}

/// A bar with one part.
pub fn single<R>(bar: Bar, ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> R {
    let mut bar = bar;
    let r = bar.left(ui, add);
    bar.done(ui);
    r
}

/// How many buttons `size` wide have place beside each other in `room`, and
/// in how many lines `n` of them are.
pub fn grid(room: f32, size: f32, n: usize) -> (usize, usize) {
    let in_line = ((room / size) as usize).max(1);
    (in_line, n.div_ceil(in_line).max(1))
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{pos2, Sense};

    /// Draws a bar with buttons as wide as `left` and `right` say, in a
    /// window `width` wide. Returns the bar and where the buttons are.
    fn drawn(width: f32, left: &[f32], right: &[f32]) -> (Rect, Vec<Rect>) {
        let ctx = egui::Context::default();
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(width, 400.0))),
            ..Default::default()
        };
        let mut out = (Rect::NOTHING, Vec::new());
        let mut shown = ctx.run_ui(input, |ui| {
            let mut bar = Bar::new(ui, "test", pos2(0.0, 0.0), width, 30.0, 3.0);
            out = (bar.rect, Vec::new());
            let mut add = |ui: &mut Ui, all: &[f32]| {
                for w in all {
                    let (r, _) = ui.allocate_exact_size(vec2(*w, 18.0), Sense::click());
                    out.1.push(r);
                }
            };
            bar.left(ui, |ui| add(ui, left));
            bar.right(ui, |ui| add(ui, right));
            bar.done(ui);
        });
        shown.textures_delta.clear();
        out
    }

    #[test]
    fn one_line_while_there_is_room() {
        let (bar, at) = drawn(500.0, &[100.0, 100.0], &[80.0, 80.0]);
        assert_eq!(bar.height(), 30.0);
        assert!(at.iter().all(|r| r.center().y == 15.0), "{at:?}");
        assert_eq!(at[0].left(), 8.0);
        assert_eq!(at[2].right(), 492.0);
    }

    /// In the first frame already, whatever the width: nothing is outside
    /// the bar or over something else.
    #[test]
    fn everything_has_a_place() {
        let mut wrong = Vec::new();
        for width in (110..900).step_by(7) {
            let (bar, at) = drawn(width as f32, &[90.0; 4], &[60.0, 85.0, 30.0]);
            for (i, r) in at.iter().enumerate() {
                if !bar.contains_rect(*r) {
                    wrong.push(format!("{width}: {r:?} is outside {bar:?}"));
                }
                if at[..i].iter().any(|o| o.shrink(0.5).intersects(*r)) {
                    wrong.push(format!("{width}: {r:?} is over another"));
                }
            }
        }
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    }

    #[test]
    fn the_right_part_goes_below_as_a_whole() {
        let (bar, at) = drawn(300.0, &[100.0, 100.0], &[80.0, 80.0]);
        assert_eq!(bar.height(), 56.0);
        assert_eq!(at[2].center().y, at[3].center().y);
        assert!(at[2].top() > at[0].bottom());
        assert_eq!(at[2].right(), 292.0);
    }

    #[test]
    fn buttons_in_lines() {
        assert_eq!(grid(260.0, 26.0, 10), (10, 1));
        assert_eq!(grid(259.0, 26.0, 10), (9, 2));
        assert_eq!(grid(3.0, 26.0, 2), (1, 2));
    }
}
