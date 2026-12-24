//! Preferences > MISC. > Middle-click scrolling (NotepadEX's own setting):
//! a middle click where something scrolls puts a mark there, and the
//! further the pointer moves from it, the faster the view scrolls that way,
//! as in web browsers. Another click, a key or the wheel ends it. With the
//! button held down it ends when the button is let go.
//!
//! It works on the input of a window, before the widgets see it
//! ([`Autoscroll`]):
//!
//! - The press is kept back for two frames, in which egui is given a turn
//!   of the wheel too small to see, down and right and then back. Who takes
//!   it scrolls: egui's scroll areas, and the views that scroll by
//!   themselves and read the wheel through [`wheel`].
//! - Where nothing scrolls, or the middle button has a meaning of its own
//!   ([`taken`]: tabs, diagrams), the press goes on to the widgets.
//! - While it scrolls the pointer stays where the mark is for egui, so that
//!   the view below it keeps the wheel, whatever the pointer is over.

use crate::motion::{pieces, AT_ONCE};
use egui::{
    vec2, Context, CursorIcon, Event, Id, Key, LayerId, Modifiers, MouseWheelSource,
    MouseWheelUnit, Order, PointerButton, Pos2, RawInput, Response, Stroke, TouchPhase, Ui, Vec2,
    Vec2b, ViewportId,
};
use std::sync::atomic::{AtomicBool, Ordering};

pub const SETTING: &str = "IDC_CHECK_MIDDLECLICKSCROLL";

static ON: AtomicBool = AtomicBool::new(true);

pub fn set(on: bool) {
    ON.store(on, Ordering::Relaxed);
}

/// This far from the mark, in points, the view stands still.
const DEAD: f32 = 10.0;
/// The radius of the mark.
const MARK: f32 = 13.0;
/// The turn of the wheel that asks who scrolls, in points.
const ASK: f32 = 0.001;

/// How fast the view scrolls with the pointer `d` points from the mark, in
/// points per second: slowly near it, for reading along, and quickly far
/// from it.
fn speed(d: f32) -> f32 {
    let far = (d.abs() - DEAD).max(0.0);
    (far * 4.0 + far * far * 0.03) * d.signum()
}

fn either(a: Vec2b, b: Vec2b) -> Vec2b {
    Vec2b::new(a.x || b.x, a.y || b.y)
}

/// What the wheel turned in this frame, for a view under the pointer that
/// scrolls by itself along `axes`.
pub fn wheel(ui: &Ui, axes: impl Into<Vec2b>) -> Vec2 {
    let axes = axes.into();
    let asked = ui
        .ctx()
        .with_plugin(|a: &mut Autoscroll| match &mut a.state {
            State::Asking(q) if q.asked => {
                q.found = either(q.found, axes);
                true
            }
            _ => false,
        });
    if asked == Some(true) {
        return Vec2::ZERO;
    }
    ui.input(|i| i.smooth_scroll_delta())
}

/// Says that a middle click on `resp` has a meaning of its own.
pub fn taken(resp: &Response) {
    if resp.contains_pointer() {
        resp.ctx.with_plugin(|a: &mut Autoscroll| {
            if let State::Asking(q) = &mut a.state {
                q.taken = true;
            }
        });
    }
}

#[derive(Default)]
pub struct Autoscroll {
    viewport: ViewportId,
    state: State,
    /// Buttons whose press no widget saw: nor do they see them let go.
    pressed: Vec<PointerButton>,
}

#[derive(Default)]
enum State {
    #[default]
    Idle,
    Asking(Question),
    On(Scroll),
}

/// Whether something scrolls at `pos`.
struct Question {
    pos: Pos2,
    /// The press, and what came after it.
    events: Vec<Event>,
    turns: u8,
    /// This pass has the small turn of the wheel in it.
    asked: bool,
    found: Vec2b,
    taken: bool,
}

struct Scroll {
    /// Where the mark is.
    from: Pos2,
    pointer: Pos2,
    /// The pointer left the window.
    gone: bool,
    /// The button is still down since the click that began it.
    held: bool,
    /// The pointer was away from the mark.
    moved: bool,
    axes: Vec2b,
    time: Option<f64>,
}

impl Scroll {
    fn away(&self) -> Vec2 {
        let d = self.pointer - self.from;
        vec2(
            if self.axes.x { d.x } else { 0.0 },
            if self.axes.y { d.y } else { 0.0 },
        )
    }

    /// Takes an event of the pointer in; what it returns is for egui.
    fn event(&mut self, e: Event, pressed: &mut Vec<PointerButton>) -> Step {
        match e {
            Event::PointerMoved(p) => {
                self.pointer = p;
                self.gone = false;
                self.moved |= self.away().abs().max_elem() > DEAD;
                Step::Kept
            }
            Event::MouseMoved(_) => Step::Kept,
            Event::PointerGone => {
                self.gone = true;
                Step::Kept
            }
            Event::PointerButton {
                button,
                pressed: true,
                ..
            } => {
                pressed.push(button);
                Step::End(None)
            }
            Event::PointerButton {
                button,
                pressed: false,
                ..
            } => {
                pressed.retain(|b| *b != button);
                if button == PointerButton::Middle && self.held {
                    self.held = false;
                    if self.moved {
                        return Step::End(None);
                    }
                }
                Step::Kept
            }
            Event::Key {
                key: Key::Escape,
                pressed: true,
                ..
            } => Step::End(None),
            Event::Key { pressed: true, .. }
            | Event::Text(_)
            | Event::MouseWheel { .. }
            | Event::Zoom(_)
            | Event::Touch { .. }
            | Event::WindowFocused(false) => Step::End(Some(e)),
            e => Step::Pass(e),
        }
    }
}

enum Step {
    Kept,
    Pass(Event),
    End(Option<Event>),
}

fn turn(delta: Vec2) -> Event {
    Event::MouseWheel {
        unit: MouseWheelUnit::Point,
        delta,
        phase: TouchPhase::Move,
        source: MouseWheelSource::Wheel,
        modifiers: Modifiers::NONE,
    }
}

impl Autoscroll {
    /// A middle click in `events`: keeps it and what follows it back.
    fn begin(&mut self, ctx: &Context, input: &mut RawInput) {
        let press = |e: &Event| match e {
            Event::PointerButton {
                pos,
                button: PointerButton::Middle,
                pressed: true,
                modifiers,
            } if modifiers.is_none() => Some(*pos),
            _ => None,
        };
        let found = input.events.iter().enumerate();
        let Some((at, pos)) = found.filter_map(|(i, e)| Some((i, press(e)?))).next() else {
            return;
        };
        // another button is dragging something
        if ctx.viewport_for(input.viewport_id, |v| v.input.pointer.any_down()) {
            return;
        }
        self.viewport = input.viewport_id;
        self.pressed.clear();
        self.state = State::Asking(Question {
            pos,
            events: input.events.split_off(at),
            turns: 0,
            asked: false,
            found: Vec2b::FALSE,
            taken: false,
        });
        self.ask(ctx, input);
    }

    /// Gives egui the next small turn, or acts on what the two found.
    fn ask(&mut self, ctx: &Context, input: &mut RawInput) {
        let State::Asking(q) = &mut self.state else {
            return;
        };
        let turns = q.turns;
        if turns < 2 {
            q.turns += 1;
            q.asked = true;
            let by = if turns == 0 { -ASK } else { ASK };
            input.events.push(Event::PointerMoved(q.pos));
            input.events.push(turn(Vec2::splat(by)));
            ctx.request_repaint_of(self.viewport);
            return;
        }
        let State::Asking(q) = std::mem::take(&mut self.state) else {
            return;
        };
        // X11 and Wayland: a middle click into a text field pastes there
        let pastes = q
            .events
            .iter()
            .any(|e| matches!(e, Event::MiddleClickPaste { .. }))
            && ctx
                .viewport_for(self.viewport, |v| v.hits.click.map(|w| w.id))
                .is_some_and(|id| egui::TextEdit::load_state(ctx, id).is_some());
        if !q.found.any() || q.taken || pastes {
            input.events.extend(q.events);
            return;
        }
        self.state = State::On(Scroll {
            from: q.pos,
            pointer: q.pos,
            gone: false,
            held: true,
            moved: false,
            axes: q.found,
            time: input.time,
        });
        self.pressed.push(PointerButton::Middle);
        input.events.extend(q.events.into_iter().skip(1));
        self.scroll(ctx, input);
    }

    fn scroll(&mut self, ctx: &Context, input: &mut RawInput) {
        let State::On(s) = &mut self.state else {
            return;
        };
        let mut out = Vec::new();
        let mut events = std::mem::take(&mut input.events).into_iter();
        let mut ended = !ON.load(Ordering::Relaxed) || !input.focused;
        while !ended {
            let Some(e) = events.next() else { break };
            match s.event(e, &mut self.pressed) {
                Step::Kept => {}
                Step::Pass(e) => out.push(e),
                Step::End(e) => {
                    // the pointer is where it is again
                    out.push(match s.gone {
                        true => Event::PointerGone,
                        false => Event::PointerMoved(s.pointer),
                    });
                    out.extend(e);
                    ended = true;
                }
            }
        }
        out.extend(events);
        if ended {
            self.state = State::Idle;
            input.events = out;
            self.let_go(input);
            ctx.request_repaint_of(self.viewport);
            return;
        }
        let dt = match (input.time, s.time) {
            (Some(now), Some(then)) => (now - then) as f32,
            _ => input.predicted_dt,
        };
        s.time = input.time;
        let away = s.away();
        let by = vec2(speed(away.x), speed(away.y)) * dt.clamp(0.0, 0.1);
        if by != Vec2::ZERO {
            // in pieces egui scrolls by at once
            out.extend(pieces(turn(-by), AT_ONCE, AT_ONCE));
        }
        if speed(away.x) != 0.0 || speed(away.y) != 0.0 {
            ctx.request_repaint_of(self.viewport);
        }
        input.events = out;
    }

    /// Takes the end of a press that no widget saw out of `input`.
    fn let_go(&mut self, input: &mut RawInput) {
        input.events.retain(|e| match e {
            Event::PointerButton {
                button,
                pressed: false,
                ..
            } => match self.pressed.iter().position(|b| b == button) {
                Some(i) => {
                    self.pressed.remove(i);
                    false
                }
                None => true,
            },
            _ => true,
        });
    }
}

impl egui::Plugin for Autoscroll {
    fn debug_name(&self) -> &'static str {
        "notepadex middle-click scrolling"
    }

    fn input_hook(&mut self, ctx: &Context, input: &mut RawInput) {
        let here = input.viewport_id == self.viewport;
        match &mut self.state {
            State::Asking(q) if here => {
                q.events.append(&mut input.events);
                self.ask(ctx, input);
            }
            State::On(_) if here => self.scroll(ctx, input),
            // a window that is gone cannot end what was in it
            _ => {
                if here {
                    self.let_go(input);
                }
                if ON.load(Ordering::Relaxed) {
                    self.begin(ctx, input);
                }
            }
        }
    }

    fn on_end_pass(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        if ctx.viewport_id() != self.viewport {
            return;
        }
        match &mut self.state {
            State::Asking(q) if q.asked => {
                q.asked = false;
                // a scroll area takes what it scrolls by
                let left = ctx.input(|i| i.smooth_scroll_delta);
                q.found = either(q.found, Vec2b::new(left.x == 0.0, left.y == 0.0));
            }
            State::On(s) => {
                mark(&ctx, s);
                ctx.set_cursor_icon(cursor(s));
            }
            _ => {}
        }
    }
}

/// The circle with an arrow each way the view scrolls.
fn mark(ctx: &Context, s: &Scroll) {
    let v = ctx.global_style().visuals.clone();
    let p = ctx.layer_painter(LayerId::new(Order::Tooltip, Id::unique("autoscroll mark")));
    let ink = v.strong_text_color();
    let c = s.from;
    p.circle(
        c,
        MARK,
        v.window_fill.gamma_multiply(0.92),
        Stroke::new(1.0, ink.gamma_multiply(0.6)),
    );
    p.circle_filled(c, 1.8, ink);
    let arrow = |to: Vec2| {
        let side = vec2(to.y, to.x) * 3.2;
        let base = c + to * 6.0;
        p.add(egui::Shape::convex_polygon(
            vec![c + to * 10.0, base + side, base - side],
            ink,
            Stroke::NONE,
        ));
    };
    if s.axes.y {
        arrow(vec2(0.0, -1.0));
        arrow(vec2(0.0, 1.0));
    }
    if s.axes.x {
        arrow(vec2(-1.0, 0.0));
        arrow(vec2(1.0, 0.0));
    }
}

/// The pointer shows the way the view scrolls.
fn cursor(s: &Scroll) -> CursorIcon {
    let away = s.away();
    let way = |d: f32| match speed(d) {
        v if v > 0.0 => 1,
        v if v < 0.0 => -1,
        _ => 0,
    };
    match (way(away.x), way(away.y)) {
        (0, -1) => CursorIcon::ResizeNorth,
        (0, 1) => CursorIcon::ResizeSouth,
        (-1, 0) => CursorIcon::ResizeWest,
        (1, 0) => CursorIcon::ResizeEast,
        (-1, -1) => CursorIcon::ResizeNorthWest,
        (1, -1) => CursorIcon::ResizeNorthEast,
        (-1, 1) => CursorIcon::ResizeSouthWest,
        (1, 1) => CursorIcon::ResizeSouthEast,
        _ => CursorIcon::AllScroll,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::pos2;

    #[test]
    fn further_is_faster() {
        assert_eq!(speed(DEAD), 0.0);
        assert_eq!(speed(-DEAD), 0.0);
        assert!(speed(20.0) > 0.0 && speed(-20.0) == -speed(20.0));
        assert!(speed(200.0) > 5.0 * speed(60.0));
    }

    #[test]
    fn the_cursor_points_the_way() {
        let mut s = Scroll {
            from: pos2(100.0, 100.0),
            pointer: pos2(100.0, 100.0),
            gone: false,
            held: false,
            moved: false,
            axes: Vec2b::TRUE,
            time: None,
        };
        assert_eq!(cursor(&s), CursorIcon::AllScroll);
        s.pointer = pos2(150.0, 40.0);
        assert_eq!(cursor(&s), CursorIcon::ResizeNorthEast);
        s.axes.x = false;
        assert_eq!(cursor(&s), CursorIcon::ResizeNorth);
    }
}
