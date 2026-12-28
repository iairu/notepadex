//! NotepadEX: how often the main window is drawn. The published version draws
//! whenever something asks for it, as fast as the screen. This can also draw
//! at a steady rate whether or not something changed, and keep below one.
//!
//! The frames of a steady rate are at fixed times ([`Clock`]), so that the
//! time one takes does not move the next one. Keys and clicks do not wait for
//! them: they get a frame of their own at once, between two others.

use core::sync::atomic::{AtomicU64, Ordering};
use core::time::Duration;
use std::time::Instant;

use winit::event::{ElementState, WindowEvent};

/// How often the main window is drawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pace {
    /// When something asks for it, as often as the screen shows a picture.
    Variable,
    /// When something asks for it, but not again before this time is over.
    AtMost(Duration),
    /// Once in this time.
    Constant(Duration),
    /// One frame after the other, without waiting for the screen.
    Unlimited,
}

/// What is set: 0 for variable, all ones for unlimited, else nanoseconds, with
/// this bit when they are a limit.
static PACE: AtomicU64 = AtomicU64::new(0);
const LIMIT: u64 = 1 << 63;

/// From the next frame on.
pub fn set_pace(pace: Pace) {
    let nanos = |d: Duration| (d.as_nanos() as u64).clamp(1, LIMIT - 1);
    let value = match pace {
        Pace::Variable => 0,
        Pace::AtMost(d) => LIMIT | nanos(d).min(LIMIT - 2),
        Pace::Constant(d) => nanos(d),
        Pace::Unlimited => u64::MAX,
    };
    PACE.store(value, Ordering::Relaxed);
}

pub(super) fn pace() -> Pace {
    match PACE.load(Ordering::Relaxed) {
        0 => Pace::Variable,
        u64::MAX => Pace::Unlimited,
        n if n & LIMIT != 0 => Pace::AtMost(Duration::from_nanos(n & !LIMIT)),
        n => Pace::Constant(Duration::from_nanos(n)),
    }
}

/// Whether frames are handed to the screen without waiting until it has shown
/// the one before. A steady rate has its own clock: waiting for the screen
/// too would let frames queue up in the driver, and a key would show behind
/// all of them. The compositors of Windows and macOS always show whole
/// frames. X11 may have none, so there only what is faster than most screens
/// does not wait.
pub(super) fn swaps_at_once() -> bool {
    match pace() {
        Pace::Variable | Pace::AtMost(_) => false,
        Pace::Constant(d) => {
            cfg!(any(target_os = "windows", target_os = "macos")) || d < Duration::from_millis(16)
        }
        Pace::Unlimited => true,
    }
}

/// Whether the frame that shows this event is drawn at once.
pub(super) fn is_urgent(event: &WindowEvent) -> bool {
    match event {
        WindowEvent::KeyboardInput { event, .. } => event.state == ElementState::Pressed,
        // (of a wheel or a touchpad there are more than frames)
        WindowEvent::CursorMoved { .. }
        | WindowEvent::MouseWheel { .. }
        | WindowEvent::PinchGesture { .. }
        | WindowEvent::PanGesture { .. }
        | WindowEvent::ModifiersChanged(_)
        | WindowEvent::Moved(_) => false,
        _ => true,
    }
}

/// When the frames of the main window are due.
#[derive(Default)]
pub(super) struct Clock {
    /// When the last one was due or, with a limit, began.
    last: Option<Instant>,
    /// The time between them that this is for.
    every: Duration,
    /// The one of a steady rate that comes next, until it begins.
    due: Option<Instant>,
}

impl Clock {
    /// A frame begins.
    pub fn frame(&mut self, now: Instant) {
        if let Pace::AtMost(_) = pace() {
            (self.last, self.due) = (Some(now), None);
        } else if self.due.is_some_and(|due| due <= now) {
            self.last = self.due.take();
        }
    }

    /// The next frame that is due although nothing asks for it.
    pub fn next(&mut self, now: Instant) -> Option<Instant> {
        match pace() {
            Pace::Variable | Pace::AtMost(_) => None,
            Pace::Unlimited => Some(now),
            Pace::Constant(every) => Some(self.after(every, now)),
        }
    }

    /// When something that wants a frame at `when` gets it.
    pub fn allow(&mut self, when: Instant, now: Instant) -> Instant {
        match pace() {
            Pace::Variable | Pace::Unlimited => when,
            Pace::Constant(every) => when.max(self.after(every, now)),
            Pace::AtMost(every) => self.last.map_or(when, |last| when.max(last + every)),
        }
    }

    /// The next time in steps of `every`. One that is over by less than half
    /// a step is now: the frame before took long, or a key had one of its own
    /// meanwhile. Those before it are left out, not made up for.
    fn after(&mut self, every: Duration, now: Instant) -> Instant {
        if self.every != every {
            (self.every, self.last, self.due) = (every, None, None);
        }
        if let Some(due) = self.due {
            return due;
        }
        let last = *self.last.get_or_insert(now);
        let gone = now.saturating_duration_since(last).as_nanos();
        let step = every.as_nanos();
        let steps = ((gone + step / 2) / step).max(1);
        let due = last + Duration::from_nanos((steps * step) as u64);
        self.due = Some(due);
        due
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One test, as what is set is the program's.
    #[test]
    fn frames_are_due_at_even_times() {
        let ms = Duration::from_millis;
        let start = Instant::now();
        let mut clock = Clock::default();
        for pace in [
            Pace::Variable,
            Pace::Unlimited,
            Pace::AtMost(ms(200)),
            Pace::Constant(ms(5)),
        ] {
            set_pace(pace);
            assert_eq!(super::pace(), pace);
        }

        set_pace(Pace::Constant(ms(10)));
        assert_eq!(clock.next(start), Some(start + ms(10)));
        // a frame that takes long does not move the next one
        clock.frame(start + ms(11));
        assert_eq!(clock.next(start + ms(17)), Some(start + ms(20)));
        // nor does a key between two of them
        clock.frame(start + ms(13));
        assert_eq!(clock.next(start + ms(15)), Some(start + ms(20)));
        // one that came meanwhile follows it
        clock.frame(start + ms(18));
        assert_eq!(clock.next(start + ms(23)), Some(start + ms(20)));
        // and one that it was a little too long for, too
        clock.frame(start + ms(23));
        assert_eq!(clock.next(start + ms(34)), Some(start + ms(30)));
        // more are left out
        clock.frame(start + ms(34));
        assert_eq!(clock.next(start + ms(66)), Some(start + ms(70)));
        // what asks earlier waits for the next one
        assert_eq!(clock.allow(start + ms(67), start + ms(67)), start + ms(70));
        assert_eq!(clock.allow(start + ms(99), start + ms(67)), start + ms(99));

        set_pace(Pace::AtMost(ms(200)));
        clock.frame(start + ms(100));
        assert_eq!(clock.next(start + ms(110)), None);
        assert_eq!(
            clock.allow(start + ms(110), start + ms(110)),
            start + ms(300)
        );
        assert_eq!(
            clock.allow(start + ms(400), start + ms(110)),
            start + ms(400)
        );

        set_pace(Pace::Unlimited);
        assert_eq!(clock.next(start), Some(start));
        assert!(swaps_at_once());
        set_pace(Pace::Variable);
        assert_eq!(clock.allow(start, start), start);
        assert!(clock.next(start).is_none() && !swaps_at_once());
    }
}
