//! Sound of any sample rate to the 16 kHz the models hear (and back, for a
//! voice call): a windowed sinc filter, fed in pieces (from the microphone)
//! or at once (from a file).

use crate::SAMPLE_RATE;

/// Zero crossings of the sinc on each side.
const WIDTH: f64 = 12.0;

pub struct Resampler {
    /// Input and output samples a step, in lowest terms.
    up: u64,
    down: u64,
    /// Samples needed before and after the place of an output sample.
    reach: usize,
    /// The filter at each of the `up` places between two input samples.
    filters: Vec<f32>,
    /// Input not yet done with; `first` is the number of its first sample.
    input: Vec<f32>,
    first: i64,
    /// The next output sample.
    next: u64,
}

fn gcd(a: u64, b: u64) -> u64 {
    if b == 0 {
        a
    } else {
        gcd(b, a % b)
    }
}

impl Resampler {
    /// From `rate` to 16 kHz.
    pub fn new(rate: u32) -> Resampler {
        Resampler::between(rate, SAMPLE_RATE)
    }

    /// From one rate to another.
    pub fn between(from: u32, to: u32) -> Resampler {
        let (from, to) = (from.max(1), to.max(1));
        let d = gcd(from as u64, to as u64);
        let (up, down) = (to as u64 / d, from as u64 / d);
        // the lower of the two rates limits what can be kept
        let cut = (up as f64 / down as f64).min(1.0) * 0.95;
        let reach = (WIDTH / cut).ceil() as usize;
        let mut filters = Vec::new();
        if up != down {
            for phase in 0..up {
                let shift = phase as f64 / up as f64;
                let start = filters.len();
                for i in 0..2 * reach {
                    // the place of this input sample from the output one
                    let x = i as f64 - (reach as f64 - 1.0) - shift;
                    let w = x / reach as f64;
                    let window = if w.abs() < 1.0 {
                        let a = std::f64::consts::PI * w;
                        0.42 + 0.5 * a.cos() + 0.08 * (2.0 * a).cos()
                    } else {
                        0.0
                    };
                    let a = std::f64::consts::PI * x * cut;
                    let sinc = if a.abs() < 1e-9 { 1.0 } else { a.sin() / a };
                    filters.push((sinc * window) as f32);
                }
                let sum: f32 = filters[start..].iter().sum();
                filters[start..].iter_mut().for_each(|f| *f /= sum);
            }
        }
        Resampler {
            up,
            down,
            reach,
            filters,
            // silence before the start
            input: vec![0.0; reach],
            first: -(reach as i64),
            next: 0,
        }
    }

    /// The output that `samples` make possible, added to `out`.
    pub fn push(&mut self, samples: &[f32], out: &mut Vec<f32>) {
        if self.up == self.down {
            out.extend_from_slice(samples);
            return;
        }
        self.input.extend_from_slice(samples);
        let taps = 2 * self.reach;
        loop {
            let place = self.next * self.down;
            let from = (place / self.up) as i64 - (self.reach as i64 - 1) - self.first;
            let from = from.max(0) as usize;
            let Some(input) = self.input.get(from..from + taps) else {
                // what no later sample needs goes
                let done = from.min(self.input.len());
                self.input.drain(..done);
                self.first += done as i64;
                return;
            };
            let phase = (place % self.up) as usize * taps;
            let filter = &self.filters[phase..phase + taps];
            out.push(input.iter().zip(filter).map(|(a, b)| a * b).sum());
            self.next += 1;
        }
    }

    /// The last of the output, after the end of the input.
    pub fn finish(mut self, out: &mut Vec<f32>) {
        if self.up != self.down {
            self.push(&vec![0.0; self.reach], out);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(rate: u32, hz: f32) -> Vec<f32> {
        (0..rate)
            .map(|i| (i as f32 / rate as f32 * hz * std::f32::consts::TAU).sin())
            .collect()
    }

    fn all(rate: u32, input: &[f32]) -> Vec<f32> {
        let mut r = Resampler::new(rate);
        let mut out = Vec::new();
        r.push(input, &mut out);
        r.finish(&mut out);
        out
    }

    #[test]
    fn keeps_the_tone() {
        for rate in [8000, 22050, 44100, 48000, 96000] {
            let out = all(rate, &tone(rate, 440.0));
            assert!(out.len().abs_diff(16000) <= 1, "{rate}: {}", out.len());
            let want = tone(16000, 440.0);
            let worst = (100..15900)
                .map(|i| (out[i] - want[i]).abs())
                .fold(0.0, f32::max);
            assert!(worst < 0.01, "{rate}: {worst}");
        }
    }

    #[test]
    fn drops_what_16_khz_cannot_hold() {
        let out = all(48000, &tone(48000, 12000.0));
        assert!(out[200..15800].iter().all(|x| x.abs() < 0.01));
    }

    #[test]
    fn pieces_are_the_same_as_the_whole() {
        let input = tone(44100, 300.0);
        let mut r = Resampler::new(44100);
        let mut out = Vec::new();
        for piece in input.chunks(37) {
            r.push(piece, &mut out);
        }
        r.finish(&mut out);
        assert_eq!(out, all(44100, &input));
    }

    #[test]
    fn goes_back_up() {
        for rate in [44100, 48000] {
            let mut out = Vec::new();
            let mut r = Resampler::between(16000, rate);
            r.push(&tone(16000, 440.0), &mut out);
            r.finish(&mut out);
            assert!(out.len().abs_diff(rate as usize) <= 3, "{}", out.len());
            let want = tone(rate, 440.0);
            assert!((500..rate as usize - 500).all(|i| (out[i] - want[i]).abs() < 0.01));
        }
    }

    #[test]
    fn sixteen_khz_is_left_alone() {
        assert_eq!(all(16000, &[0.1, 0.2]), [0.1, 0.2]);
    }
}
