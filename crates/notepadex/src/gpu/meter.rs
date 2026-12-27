//! How long a frame takes, and how many there are in a second.

use std::cell::RefCell;
use std::collections::VecDeque;

/// The frames of this many seconds are counted.
const SPAN: f64 = 1.0;
/// Numbers that change more often cannot be read.
const STILL: f64 = 0.4;

const WAIT: &str = "measuring...";

#[derive(Default)]
struct Meter {
    /// When each frame began, and the seconds the one before it took.
    frames: VecDeque<(f64, f32)>,
    text: String,
    said: f64,
    /// The counter of the editor, and when it was written.
    count: (usize, f64),
}

thread_local! {
    static METER: RefCell<Meter> = RefCell::default();
}

/// Every frame of the main window: the seconds that eframe says the last one
/// took, without the time it waited for the screen.
pub fn measured(ctx: &egui::Context, seconds: Option<f32>) {
    let now = ctx.input(|i| i.time);
    METER.with_borrow_mut(|m| m.add(now, seconds.unwrap_or(0.0)));
}

/// "1.2 ms, 60 fps".
pub fn text(ctx: &egui::Context) -> String {
    let now = ctx.input(|i| i.time);
    METER.with_borrow_mut(|m| {
        if m.text.is_empty() || (now - m.said).abs() >= STILL {
            m.text = m.say();
            m.said = now;
        }
        m.text.clone()
    })
}

/// The frames of the last second, as a number that can be read, and whether it
/// will be another one when nothing more is drawn.
pub fn frames_in_a_second(ctx: &egui::Context) -> (usize, bool) {
    let now = ctx.input(|i| i.time);
    METER.with_borrow_mut(|m| (m.count(now), m.count.0 > 1 || m.frames.len() > 1))
}

pub fn ms(ms: f32) -> String {
    match ms {
        ms if ms < 10.0 => format!("{ms:.1} ms"),
        ms => format!("{ms:.0} ms"),
    }
}

/// While the numbers are in sight, one frame follows the other: otherwise
/// NotepadEX draws only what changes, and there is nothing to measure.
pub fn keep_drawing(ctx: &egui::Context) {
    // (the interface tests wait until nothing moves)
    if cfg!(test) {
        return;
    }
    if ctx.input(|i| i.focused) {
        ctx.request_repaint();
        ctx.request_repaint_of(egui::ViewportId::ROOT);
    }
}

impl Meter {
    fn add(&mut self, now: f64, seconds: f32) {
        // the clock of another context, or a pause
        if self.frames.back().is_some_and(|(t, _)| *t > now) {
            self.frames.clear();
        }
        self.frames.push_back((now, seconds));
        while self.frames.front().is_some_and(|(t, _)| now - t > SPAN) {
            self.frames.pop_front();
        }
    }

    fn count(&mut self, now: f64) -> usize {
        // a second begins and ends with a frame
        let n = self.frames.len().saturating_sub(1).max(1);
        if self.count.0 == 0 || (now - self.count.1).abs() >= STILL || n == 1 {
            self.count = (n, now);
        }
        self.count.0
    }

    fn say(&self) -> String {
        let n = self.frames.len();
        let (Some(first), Some(last)) = (self.frames.front(), self.frames.back()) else {
            return WAIT.into();
        };
        if n < 3 {
            return WAIT.into();
        }
        let mean = self.frames.iter().map(|(_, s)| s).sum::<f32>() / n as f32;
        let span = last.0 - first.0;
        let fps = if span > 0.0 {
            (n - 1) as f64 / span
        } else {
            0.0
        };
        format!("{}, {fps:.0} fps", ms(mean * 1000.0))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_counter_goes_down_when_nothing_is_drawn() {
        let mut m = Meter::default();
        for n in 0..=120 {
            m.add(f64::from(n) / 60.0, 0.002);
        }
        assert!((59..=61).contains(&m.count(2.0)));
        // it stands still long enough to be read
        let before = m.count(2.0);
        m.add(2.1, 0.002);
        assert_eq!(m.count(2.1), before);
        m.add(3.3, 0.002);
        assert_eq!(m.count(3.3), 1);
    }

    #[test]
    fn counts_the_frames_of_the_last_second() {
        let mut m = Meter::default();
        assert_eq!(m.say(), WAIT);
        for n in 0..300 {
            m.add(f64::from(n) / 60.0, 0.0023);
        }
        assert!(m.frames.len() <= 62);
        assert_eq!(m.say(), "2.3 ms, 60 fps");
        // slower at once: after a second only that counts
        for n in 0..20 {
            m.add(5.0 + f64::from(n) / 10.0, 0.0512);
        }
        assert_eq!(m.say(), "51 ms, 10 fps");
        m.add(0.0, 0.001);
        assert_eq!(m.frames.len(), 1);
    }
}
