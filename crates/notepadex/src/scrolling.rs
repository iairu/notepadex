//! The editor scrolls by whole rows: a row is never cut off at the top of the
//! text, whichever way it was scrolled. Preferences > MISC. > Scrolling says
//! how many rows and columns a notch of the mouse wheel moves.
//!
//! egui turns the wheel into points and spreads them over frames, so that a
//! notch is no longer known by the time a view sees it. [`Turns`] keeps the
//! wheel as it was turned, and the text editors take it from there
//! ([`take`]) before they draw: a notch is on screen in the same frame. A
//! finger on a touchpad scrolls by the way it goes, a row whenever it has
//! gone as far as one.
//!
//! With the Windows key (Super) held, or Control on a Mac, everything scrolls
//! [`FASTER`] times as far, with Shift sideways ([`Faster`]). Ctrl, or Cmd on
//! a Mac, zooms.

use crate::dialogs::Dialogs;
use egui::{
    vec2, Context, Event, MouseWheelUnit, RawInput, TouchPhase, Ui, Vec2, Vec2b, ViewportId,
};
use std::sync::atomic::{AtomicU32, Ordering};

const PAGE: &str = "MISC.";
pub const ROWS: &str = "IDC_SCROLLROWS_EDIT";
pub const COLUMNS: &str = "IDC_SCROLLCOLUMNS_EDIT";
/// The most a notch can be set to.
pub const MOST: u32 = 1000;
/// What a notch moves where the system does not say: what Windows starts
/// with.
const USUAL: u32 = 3;
/// What Windows says for a page a notch (`WHEEL_PAGESCROLL`).
const PAGE_A_NOTCH: u32 = u32::MAX;

/// The settings; 0: as the system has it.
static SET: [AtomicU32; 2] = [AtomicU32::new(0), AtomicU32::new(0)];
/// Columns and rows as the system has them.
static SYSTEM: [AtomicU32; 2] = [AtomicU32::new(USUAL), AtomicU32::new(USUAL)];
/// Seconds between two looks at the setting of the system.
const LOOK_AGAIN: f64 = 1.0;

/// Every frame: takes the settings over.
pub fn sync(dialogs: &Dialogs, ctx: &Context) {
    let page = dialogs.preference_page(PAGE);
    for (at, id) in SET.iter().zip([COLUMNS, ROWS]) {
        at.store(number(page.text(id)), Ordering::Relaxed);
    }
    let now = ctx.input(|i| i.time);
    let id = egui::Id::unique("the wheel of the system");
    let due = ctx.data_mut(|d| {
        let due = d
            .get_temp::<f64>(id)
            .is_none_or(|at| now - at >= LOOK_AGAIN);
        if due {
            d.insert_temp(id, now);
        }
        due
    });
    if due {
        for (at, n) in SYSTEM.iter().zip(ask_system()) {
            at.store(n, Ordering::Relaxed);
        }
    }
}

/// What is in the field; empty or no number: 0, as the system has it.
fn number(text: &str) -> u32 {
    text.trim().parse::<u32>().map_or(0, |n| n.min(MOST))
}

#[cfg(all(windows, not(test)))]
fn ask_system() -> [u32; 2] {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        SystemParametersInfoW, SPI_GETWHEELSCROLLCHARS, SPI_GETWHEELSCROLLLINES,
    };
    [SPI_GETWHEELSCROLLCHARS, SPI_GETWHEELSCROLLLINES].map(|what| {
        let mut n = USUAL;
        // SAFETY: gets a UINT
        let known = unsafe { SystemParametersInfoW(what, 0, (&raw mut n).cast(), 0) != 0 };
        if known {
            n
        } else {
            USUAL
        }
    })
}

#[cfg(not(all(windows, not(test))))]
fn ask_system() -> [u32; 2] {
    [USUAL; 2]
}

/// How far a notch goes along `axis` (0: columns, 1: rows) in a view that
/// shows `page` of them.
fn notch(axis: usize, page: f32) -> f32 {
    let n = match SET[axis].load(Ordering::Relaxed) {
        0 => SYSTEM[axis].load(Ordering::Relaxed),
        n => n,
    };
    match n {
        PAGE_A_NOTCH => page,
        n => n as f32,
    }
}

/// How many times as far the wheel scrolls with the key for it held.
pub const FASTER: f32 = 5.0;

/// Makes the wheel scroll faster with the key for it, in every window. It has
/// to come before the other plugins that take the wheel.
pub struct Faster;

impl egui::Plugin for Faster {
    fn debug_name(&self) -> &'static str {
        "notepadex faster scrolling"
    }

    fn input_hook(&mut self, _ctx: &Context, input: &mut RawInput) {
        let mac = crate::shortcuts::mac::on();
        for e in &mut input.events {
            if let Event::MouseWheel {
                delta, modifiers, ..
            } = e
            {
                if goes_faster(mac, *modifiers) {
                    *delta *= FASTER;
                    // egui zooms with any of these
                    modifiers.ctrl = false;
                    modifiers.command = false;
                    modifiers.mac_cmd = false;
                }
            }
        }
    }
}

/// Whether the key for faster scrolling is held and the one for zooming is
/// not. The Windows key is `mac_cmd` in the events of the wheel: so say
/// browsers, and our eframe (its NOTEPADEX.md).
fn goes_faster(mac: bool, m: egui::Modifiers) -> bool {
    if mac {
        m.ctrl && !m.mac_cmd
    } else {
        m.mac_cmd && !m.ctrl
    }
}

/// How the wheel was turned in a frame. Up and left are positive, as egui
/// has it.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Turn {
    notches: Vec2,
    pages: Vec2,
    /// By a finger, or by middle-click scrolling.
    points: Vec2,
}

/// Keeps how the wheel was turned in each window. It has to come before
/// [`crate::motion::Wheel`], which takes notches apart, and after
/// [`crate::autoscroll::Autoscroll`], which turns the wheel itself.
#[derive(Default)]
pub struct Turns(Vec<(ViewportId, Turn)>);

impl egui::Plugin for Turns {
    fn debug_name(&self) -> &'static str {
        "notepadex turns of the wheel"
    }

    fn input_hook(&mut self, ctx: &Context, input: &mut RawInput) {
        self.0.retain(|(id, _)| *id != input.viewport_id);
        let turned = |e: &Event| matches!(e, Event::MouseWheel { .. });
        if input.events.iter().any(turned) {
            let options = ctx.options(|o| o.input_options.clone());
            self.0
                .push((input.viewport_id, turn(&input.events, &options)));
        }
    }
}

/// The turns of the wheel in `events` that scroll.
fn turn(events: &[Event], options: &egui::InputOptions) -> Turn {
    let mut sum = Turn::default();
    for e in events {
        let Event::MouseWheel {
            unit,
            delta,
            phase: TouchPhase::Move,
            modifiers,
            ..
        } = e
        else {
            continue;
        };
        if modifiers.matches_any(options.zoom_modifier) {
            continue;
        }
        let sideways = modifiers.matches_any(options.horizontal_scroll_modifier);
        let upright = modifiers.matches_any(options.vertical_scroll_modifier);
        let delta = match (sideways, upright) {
            (true, false) => vec2(delta.x + delta.y, 0.0),
            (false, true) => vec2(0.0, delta.x + delta.y),
            _ => *delta,
        };
        match unit {
            MouseWheelUnit::Line => sum.notches += delta,
            MouseWheelUnit::Page => sum.pages += delta,
            MouseWheelUnit::Point => sum.points += delta,
        }
    }
    sum
}

/// How far a text of `cell` large characters, with `page` of them in view,
/// is to scroll in this frame, in columns and rows (to the right and down
/// are positive).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Steps {
    pub by: Vec2,
    /// By notches of a wheel, not by a finger.
    pub notches: bool,
}

/// Takes the wheel for the view under the pointer, which scrolls along
/// `axes`: nothing else scrolls by it.
pub fn take(ui: &Ui, axes: impl Into<Vec2b>, cell: Vec2, page: Vec2) -> Steps {
    let axes = axes.into();
    // (also says that something scrolls here to a middle click that asks)
    crate::autoscroll::wheel(ui, axes);
    let id = ui.ctx().viewport_id();
    let turned = ui.ctx().with_plugin(|t: &mut Turns| {
        let (_, t) = t.0.iter_mut().find(|(v, _)| *v == id)?;
        let mut mine = *t;
        for d in 0..2 {
            for part in [&mut mine.notches, &mut mine.pages, &mut mine.points] {
                part[d] = if axes[d] { part[d] } else { 0.0 };
            }
            if axes[d] {
                (t.notches[d], t.pages[d], t.points[d]) = (0.0, 0.0, 0.0);
            }
        }
        Some(mine)
    });
    // egui hands the rest of a notch out over the next frames
    ui.input_mut(|i| {
        for d in 0..2 {
            if axes[d] {
                i.smooth_scroll_delta[d] = 0.0;
            }
        }
    });
    turned
        .flatten()
        .map_or_else(Steps::default, |t| steps(t, cell, page))
}

fn steps(t: Turn, cell: Vec2, page: Vec2) -> Steps {
    let along = |d: usize| {
        let n = notch(d, page[d]);
        // a finger goes faster too with more rows than usual
        let finger = match SET[d].load(Ordering::Relaxed) {
            0 => 1.0,
            n => n as f32 / USUAL as f32,
        };
        -(t.notches[d] * n + t.pages[d] * page[d] + t.points[d] * finger / cell[d].max(1.0))
    };
    let whole = |v: Vec2| v.x.fract() == 0.0 && v.y.fract() == 0.0;
    Steps {
        by: vec2(along(0), along(1)),
        notches: t.points == Vec2::ZERO && whole(t.notches),
    }
}

/// `offset` at the row that is nearest to it.
pub fn whole(offset: f32, row_h: f32) -> f32 {
    (offset / row_h).round() * row_h
}

/// The smallest change of `at` that has `from..to` in the `page` shown from
/// `at` on; its beginning when it does not fit.
pub fn into_view(at: f32, page: f32, from: f32, to: f32) -> f32 {
    at.max(to - page).min(from)
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{Modifiers, MouseWheelSource};

    fn wheel(unit: MouseWheelUnit, delta: Vec2, modifiers: Modifiers) -> Event {
        Event::MouseWheel {
            unit,
            delta,
            phase: TouchPhase::Move,
            source: MouseWheelSource::Wheel,
            modifiers,
        }
    }

    #[test]
    fn turns_are_added_up() {
        use MouseWheelUnit::{Line, Page, Point};
        let o = egui::InputOptions::default();
        let events = [
            wheel(Line, vec2(0.0, -1.0), Modifiers::NONE),
            wheel(Line, vec2(0.0, -1.0), Modifiers::NONE),
            wheel(Line, vec2(0.0, 1.0), Modifiers::SHIFT),
            wheel(Line, vec2(0.0, 9.0), Modifiers::CTRL | Modifiers::COMMAND),
            wheel(Point, vec2(2.0, 5.0), Modifiers::NONE),
            wheel(Page, vec2(0.0, 1.0), Modifiers::NONE),
            Event::Copy,
        ];
        let t = turn(&events, &o);
        assert_eq!(t.notches, vec2(1.0, -2.0));
        assert_eq!(t.points, vec2(2.0, 5.0));
        assert_eq!(t.pages, vec2(0.0, 1.0));
    }

    #[test]
    fn the_key_that_scrolls_faster() {
        let win = Modifiers::MAC_CMD;
        // as a browser has it
        let meta = Modifiers::MAC_CMD | Modifiers::COMMAND;
        let ctrl = Modifiers::CTRL | Modifiers::COMMAND;
        for (m, elsewhere, mac) in [
            (Modifiers::NONE, false, false),
            (Modifiers::SHIFT, false, false),
            (Modifiers::CTRL, false, true),
            (ctrl, false, true),
            (ctrl | Modifiers::SHIFT, false, true),
            (win, true, false),
            (meta, true, false),
            (meta | Modifiers::SHIFT, true, false),
            (ctrl | win, false, false),
        ] {
            assert_eq!(goes_faster(false, m), elsewhere, "{m:?}");
            assert_eq!(goes_faster(true, m), mac, "{m:?} on a Mac");
        }
    }

    #[test]
    fn what_is_in_the_field() {
        for (text, n) in [("", 0), ("x", 0), (" 5 ", 5), ("0", 0), ("99999", MOST)] {
            assert_eq!(number(text), n, "{text}");
        }
    }

    #[test]
    fn as_little_as_needed() {
        // rows 10 to 19 are shown
        assert_eq!(into_view(10.0, 10.0, 12.0, 13.0), 10.0);
        assert_eq!(into_view(10.0, 10.0, 19.0, 20.0), 10.0);
        assert_eq!(into_view(10.0, 10.0, 20.0, 21.0), 11.0);
        assert_eq!(into_view(10.0, 10.0, 9.0, 10.0), 9.0);
        assert_eq!(into_view(10.0, 10.0, 30.0, 45.0), 30.0);
        assert_eq!(whole(31.0, 20.0), 40.0);
        assert_eq!(whole(29.0, 20.0), 20.0);
    }
}
