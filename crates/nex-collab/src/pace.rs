//! How much may be on its way at once.

use std::collections::VecDeque;
use std::time::Duration;
use web_time::Instant;

/// The least and the most bytes on their way.
const LEAST: usize = 48 << 10;
const MOST: usize = 1 << 20;
/// What arrives sooner than this lets more go...
const SOON: Duration = Duration::from_millis(200);
/// ...and what takes longer than this, less.
const LATE: Duration = Duration::from_millis(450);

/// Keeps a screen from filling up a slow connection: voices and edits go
/// the same way, and would wait behind it. The other side says when it has
/// a message, and only so much is sent before it does.
#[derive(Debug)]
pub struct Pace {
    /// The messages on their way: when each was sent, and its size.
    sent: VecDeque<(Instant, usize)>,
    most: usize,
}

impl Default for Pace {
    fn default() -> Pace {
        Pace {
            sent: VecDeque::new(),
            most: 2 * LEAST,
        }
    }
}

impl Pace {
    /// How many bytes may be sent now.
    pub fn room(&self) -> usize {
        let there: usize = self.sent.iter().map(|s| s.1).sum();
        self.most.saturating_sub(there)
    }

    pub fn sent(&mut self, bytes: usize) {
        self.sent.push_back((Instant::now(), bytes));
    }

    /// The other side has the oldest message.
    pub fn arrived(&mut self) {
        let Some((at, bytes)) = self.sent.pop_front() else {
            return;
        };
        self.learn(at.elapsed(), bytes);
    }

    fn learn(&mut self, took: Duration, bytes: usize) {
        if took > LATE {
            self.most = (self.most * 3 / 4).max(LEAST);
        } else if took < SOON {
            self.most = (self.most + bytes / 2).min(MOST);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn follows_the_connection() {
        let mut p = Pace::default();
        let start = p.room();
        p.sent(start);
        assert_eq!(p.room(), 0);
        p.arrived();
        assert!(p.room() > start);
        for _ in 0..100 {
            p.learn(Duration::from_secs(1), 1000);
        }
        assert_eq!(p.room(), LEAST);
        for _ in 0..100 {
            p.learn(Duration::from_millis(5), 60_000);
        }
        assert_eq!(p.room(), MOST);
        // more answers than messages change nothing
        p.arrived();
        assert_eq!(p.room(), MOST);
    }
}
