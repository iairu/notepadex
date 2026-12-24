//! Speech played faster or slower at the same pitch: short pieces of the
//! sound are laid over each other, each where it goes on best (WSOLA).

/// How long a piece is before the next one begins, in seconds.
const HOP: f32 = 0.02;
/// How far a piece may move to fit, in seconds.
const SEARCH: f32 = 0.008;
/// Every how many frames pieces are compared.
const COARSE: usize = 4;

/// The sound is in two channels, one sample of each after another.
pub struct Stretch {
    speed: f64,
    hop: usize,
    search: usize,
    input: Vec<f32>,
    /// Where the next piece is to start, in frames of `input`.
    next: f64,
    /// How the last piece goes on: a hop, faded out under the next one.
    tail: Vec<f32>,
}

impl Stretch {
    pub fn new(rate: u32, speed: f32) -> Stretch {
        Stretch {
            speed: f64::from(speed.clamp(0.25, 4.0)),
            hop: ((rate as f32 * HOP) as usize).max(1),
            search: (rate as f32 * SEARCH) as usize,
            input: Vec::new(),
            next: 0.0,
            tail: Vec::new(),
        }
    }

    /// What `sound` makes possible, added to `out`.
    pub fn push(&mut self, sound: &[f32], out: &mut Vec<f32>) {
        if self.speed == 1.0 {
            out.extend_from_slice(sound);
            return;
        }
        self.input.extend_from_slice(sound);
        let hop = self.hop;
        loop {
            let want = self.next as usize;
            if (want + self.search + 2 * hop) * 2 > self.input.len() {
                break;
            }
            let at = if self.tail.is_empty() {
                want
            } else {
                self.best(want)
            };
            let piece = &self.input[at * 2..(at + hop) * 2];
            if self.tail.is_empty() {
                out.extend_from_slice(piece);
            } else {
                for (i, (new, old)) in piece.iter().zip(&self.tail).enumerate() {
                    let t = (i / 2) as f32 / hop as f32;
                    out.push(old * (1.0 - t) + new * t);
                }
            }
            self.tail.clear();
            self.tail
                .extend_from_slice(&self.input[(at + hop) * 2..(at + 2 * hop) * 2]);
            self.next += hop as f64 * self.speed;
        }
        // what no later piece can start in goes
        let done = (self.next as usize)
            .saturating_sub(self.search)
            .min(self.input.len() / 2);
        self.input.drain(..done * 2);
        self.next -= done as f64;
    }

    /// The place near `want` whose sound is most like the tail.
    fn best(&self, want: usize) -> usize {
        let mono = |s: &[f32], i: usize| s[i * 2] + s[i * 2 + 1];
        let from = want.saturating_sub(self.search);
        let (mut best, mut most) = (want, f32::MIN);
        for at in (from..=want + self.search).step_by(2) {
            let (mut same, mut power) = (0.0, 1e-6);
            for i in (0..self.hop).step_by(COARSE) {
                let new = mono(&self.input, at + i);
                same += new * mono(&self.tail, i);
                power += new * new;
            }
            let like = same / f32::sqrt(power);
            if like > most {
                (best, most) = (at, like);
            }
        }
        best
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn faster_at_the_same_pitch() {
        let rate = 16_000;
        let tone: Vec<f32> = (0..rate * 2)
            .flat_map(|i| {
                let v = (i as f32 * 200.0 * std::f32::consts::TAU / rate as f32).sin();
                [v, v]
            })
            .collect();
        for speed in [0.5f32, 1.0, 1.5, 2.0] {
            let mut s = Stretch::new(rate, speed);
            let mut out = Vec::new();
            for piece in tone.chunks(998) {
                s.push(piece, &mut out);
            }
            let seconds = out.len() as f32 / 2.0 / rate as f32;
            assert!((seconds - 2.0 / speed).abs() < 0.12, "{speed}: {seconds}");
            // 200 rises through zero a second, as before
            let left: Vec<f32> = out.iter().step_by(2).copied().collect();
            let rises = left
                .windows(2)
                .filter(|w| w[0] <= 0.0 && w[1] > 0.0)
                .count();
            let hz = rises as f32 / seconds;
            assert!((hz - 200.0).abs() < 6.0, "{speed}: {hz} Hz");
            // no gaps and no jumps
            let jump = left
                .windows(2)
                .map(|w| (w[1] - w[0]).abs())
                .fold(0.0, f32::max);
            assert!(jump < 0.2, "{speed}: {jump}");
        }
    }
}
