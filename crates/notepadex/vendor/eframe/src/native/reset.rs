//! NotepadEX: when the graphics device is reset (a driver that is updated or
//! that crashes, a graphics card that is taken away), everything on it is
//! gone. The integrations then let go of it and make it again for the same
//! windows. This says when they look, how long they try and when to give up.

use core::sync::atomic::{AtomicBool, Ordering};
use core::time::Duration;
use std::time::Instant;

/// Between looks whether there was a reset. OpenGL has to be asked, which
/// can make a driver wait for its own thread, so not in every frame.
const LOOK: Duration = Duration::from_millis(250);
/// Drawing that took this long is looked at right away: Windows resets a
/// device that does not answer for two seconds.
const LONG: Duration = Duration::from_millis(500);
/// Between tries.
const AGAIN: Duration = Duration::from_millis(500);
/// While a driver is installed there is none, for some seconds.
const PATIENCE: Duration = Duration::from_secs(20);
/// Until then, drawing without the graphics card is not good enough.
const PICKY: Duration = Duration::from_secs(12);
/// So many resets within [`STORM`] are too many.
const MANY: usize = 5;
const STORM: Duration = Duration::from_secs(60);

static SIMULATED: AtomicBool = AtomicBool::new(false);
static GONE: AtomicBool = AtomicBool::new(false);

/// For tests: the next frame finds the graphics device lost. `back`: it can
/// be made again.
pub fn simulate_graphics_reset(back: bool) {
    GONE.store(!back, Ordering::Relaxed);
    SIMULATED.store(true, Ordering::Relaxed);
}

/// Whether [`simulate_graphics_reset`] said that it does not come back.
pub(super) fn is_gone() -> bool {
    GONE.load(Ordering::Relaxed)
}

/// Whether [`simulate_graphics_reset`] was called since the last look.
pub(super) fn simulated() -> bool {
    SIMULATED.load(Ordering::Relaxed) && SIMULATED.swap(false, Ordering::Relaxed)
}

#[derive(Default)]
pub(super) struct Watch {
    looked: Option<Instant>,
    /// Something could not be drawn: the next frame takes it for a reset.
    failed: bool,
    /// Since when there is nothing to draw with, and when to try again.
    lost: Option<(Instant, Instant)>,
    /// The latest ones.
    resets: Vec<Instant>,
}

/// What to do about a device that is lost.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Step {
    Try,
    Wait(Instant),
    GiveUp,
}

impl Watch {
    pub fn is_lost(&self) -> bool {
        self.lost.is_some()
    }

    /// Whether it is time to look. A failure says it without a look.
    pub fn is_due(&mut self, now: Instant) -> bool {
        let due = self.looked.is_none_or(|at| now >= at + LOOK);
        if due {
            self.looked = Some(now);
        }
        due
    }

    pub fn is_long(drawing: Duration) -> bool {
        drawing >= LONG
    }

    pub fn fail(&mut self) {
        self.failed = true;
    }

    pub fn has_failed(&self) -> bool {
        self.failed
    }

    pub fn lose(&mut self, now: Instant) {
        self.failed = false;
        self.resets.retain(|at| now < *at + STORM);
        self.resets.push(now);
        self.lost = Some((now, now));
    }

    pub fn step(&self, now: Instant) -> Step {
        let Some((since, next)) = self.lost else {
            return Step::Try;
        };
        if self.resets.len() >= MANY || now >= since + PATIENCE {
            Step::GiveUp
        } else if now < next {
            Step::Wait(next)
        } else {
            Step::Try
        }
    }

    /// Whether to go on looking for a graphics card.
    #[cfg_attr(not(feature = "wgpu_no_default_features"), expect(dead_code))]
    pub fn is_picky(&self, now: Instant) -> bool {
        self.lost.is_some_and(|(since, _)| now < since + PICKY)
    }

    /// It did not work. When to try again.
    pub fn retry(&mut self, now: Instant) -> Instant {
        let next = now + AGAIN;
        if let Some((_, at)) = &mut self.lost {
            *at = next;
        }
        next
    }

    pub fn restored(&mut self, now: Instant) {
        self.lost = None;
        self.failed = false;
        self.looked = Some(now);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SECOND: Duration = Duration::from_secs(1);

    #[test]
    fn tries_until_the_driver_is_back() {
        let start = Instant::now();
        let mut watch = Watch::default();
        assert!(watch.is_due(start));
        assert!(!watch.is_due(start + LOOK / 2));
        assert!(watch.is_due(start + LOOK));

        watch.lose(start);
        assert_eq!(watch.step(start), Step::Try);
        let next = watch.retry(start);
        assert_eq!(watch.step(start), Step::Wait(next));
        assert_eq!(watch.step(next), Step::Try);
        assert!(watch.is_picky(start + SECOND));
        assert!(!watch.is_picky(start + PICKY));
        watch.restored(next);
        assert!(!watch.is_lost());
        assert!(!watch.is_due(next));
    }

    #[test]
    fn gives_up_in_the_end() {
        let start = Instant::now();
        let mut watch = Watch::default();
        watch.lose(start);
        watch.retry(start + PATIENCE);
        assert_eq!(watch.step(start + PATIENCE), Step::GiveUp);

        // it comes back each time, and is lost again
        let mut watch = Watch::default();
        for n in 1..MANY as u32 {
            watch.lose(start + SECOND * n);
            assert_eq!(watch.step(start + SECOND * n), Step::Try);
            watch.restored(start + SECOND * n);
        }
        watch.lose(start + SECOND * 10);
        assert_eq!(watch.step(start + SECOND * 10), Step::GiveUp);

        // now and then is no storm
        let mut watch = Watch::default();
        for n in 0..20 {
            let now = start + STORM * n;
            watch.lose(now);
            assert_eq!(watch.step(now), Step::Try);
            watch.restored(now);
        }
    }
}
