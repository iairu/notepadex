//! The log-mel spectrogram Whisper listens to: 30 seconds of 16 kHz sound
//! as 3000 frames of 80 (or 128) bands, computed as OpenAI's code does.

use crate::SAMPLE_RATE;
use rustfft::{num_complex::Complex, Fft, FftPlanner};
use std::sync::Arc;

const FFT: usize = 400;
const HOP: usize = 160;
const BINS: usize = FFT / 2 + 1;
/// The frames of one window.
pub const FRAMES: usize = 3000;
/// The samples of one window (30 seconds).
pub const WINDOW: usize = FRAMES * HOP;

/// One mel band: the first frequency bin it covers, and the weights from
/// there on.
struct Band {
    first: usize,
    weights: Vec<f32>,
}

pub struct LogMel {
    bands: Vec<Band>,
    window: Vec<f32>,
    fft: Arc<dyn Fft<f32>>,
}

/// Hertz to mels on Slaney's scale: linear below 1 kHz, logarithmic above.
fn hz_to_mel(hz: f64) -> f64 {
    if hz < 1000.0 {
        hz * 3.0 / 200.0
    } else {
        15.0 + (hz / 1000.0).ln() * 27.0 / 6.4f64.ln()
    }
}

fn mel_to_hz(mel: f64) -> f64 {
    if mel < 15.0 {
        mel * 200.0 / 3.0
    } else {
        1000.0 * ((mel - 15.0) * 6.4f64.ln() / 27.0).exp()
    }
}

fn bands(count: usize) -> Vec<Band> {
    let top = hz_to_mel(SAMPLE_RATE as f64 / 2.0);
    let edges: Vec<f64> = (0..count + 2)
        .map(|i| mel_to_hz(top * i as f64 / (count + 1) as f64))
        .collect();
    edges
        .windows(3)
        .map(|e| {
            let (low, mid, high) = (e[0], e[1], e[2]);
            let norm = 2.0 / (high - low);
            let weights: Vec<f32> = (0..BINS)
                .map(|bin| {
                    let hz = bin as f64 * SAMPLE_RATE as f64 / FFT as f64;
                    let up = (hz - low) / (mid - low);
                    let down = (high - hz) / (high - mid);
                    (up.min(down).max(0.0) * norm) as f32
                })
                .collect();
            let first = weights.iter().position(|w| *w > 0.0).unwrap_or(0);
            let last = weights.iter().rposition(|w| *w > 0.0).unwrap_or(0);
            Band {
                first,
                weights: weights[first..=last].to_vec(),
            }
        })
        .collect()
}

impl LogMel {
    /// `count`: 80 bands, or 128 for the large v3 models.
    pub fn new(count: usize) -> LogMel {
        LogMel {
            bands: bands(count),
            window: (0..FFT)
                .map(|i| {
                    let phase = std::f64::consts::TAU * i as f64 / FFT as f64;
                    (0.5 - 0.5 * phase.cos()) as f32
                })
                .collect(),
            fft: FftPlanner::new().plan_fft_forward(FFT),
        }
    }

    pub fn bands(&self) -> usize {
        self.bands.len()
    }

    /// The spectrogram of the first 30 seconds of `samples` (silence after
    /// their end), band by band.
    pub fn compute(&self, samples: &[f32]) -> Vec<f32> {
        let samples = &samples[..samples.len().min(WINDOW)];
        // the sound mirrored at its start, silence after its end
        let at = |i: isize| -> f32 {
            let i = i.unsigned_abs();
            samples.get(i).copied().unwrap_or(0.0)
        };
        let mut out = vec![0f32; self.bands.len() * FRAMES];
        let mut frame = vec![Complex::new(0f32, 0f32); FFT];
        let mut scratch = vec![Complex::new(0f32, 0f32); self.fft.get_inplace_scratch_len()];
        let mut power = [0f32; BINS];
        for t in 0..FRAMES {
            let start = (t * HOP) as isize - (FFT / 2) as isize;
            if start >= samples.len() as isize {
                for band in 0..self.bands.len() {
                    out[band * FRAMES + t] = 1e-10f32.log10();
                }
                continue;
            }
            for (i, slot) in frame.iter_mut().enumerate() {
                *slot = Complex::new(at(start + i as isize) * self.window[i], 0.0);
            }
            self.fft.process_with_scratch(&mut frame, &mut scratch);
            for (p, c) in power.iter_mut().zip(&frame) {
                *p = c.norm_sqr();
            }
            for (i, band) in self.bands.iter().enumerate() {
                let energy: f32 = band
                    .weights
                    .iter()
                    .zip(&power[band.first..])
                    .map(|(w, p)| w * p)
                    .sum();
                out[i * FRAMES + t] = energy.max(1e-10).log10();
            }
        }
        let loudest = out.iter().copied().fold(f32::MIN, f32::max);
        for v in &mut out {
            *v = (v.max(loudest - 8.0) + 4.0) / 4.0;
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mel_scale_round_trips() {
        for hz in [0.0, 440.0, 1000.0, 4000.0, 8000.0] {
            assert!((mel_to_hz(hz_to_mel(hz)) - hz).abs() < 1e-6);
        }
    }

    /// Values of librosa.filters.mel(sr=16000, n_fft=400, n_mels=80),
    /// which Whisper ships as mel_filters.npz.
    #[test]
    fn bands_are_librosas() {
        let b = bands(80);
        assert_eq!(b[0].first, 1);
        assert!(
            (b[0].weights[0] - 0.024_862_6).abs() < 1e-5,
            "{}",
            b[0].weights[0]
        );
    }

    #[test]
    fn a_tone_lights_its_band() {
        let mel = LogMel::new(80);
        let tone: Vec<f32> = (0..16000)
            .map(|i| (i as f32 * 1000.0 * std::f32::consts::TAU / 16000.0).sin() * 0.5)
            .collect();
        let out = mel.compute(&tone);
        assert_eq!(out.len(), 80 * FRAMES);
        let at = |band: usize, t: usize| out[band * FRAMES + t];
        let loudest = (0..80)
            .max_by(|a, b| at(*a, 50).total_cmp(&at(*b, 50)))
            .unwrap();
        // 1 kHz is mel 15 of 45.2: band 26
        assert!((25..=27).contains(&loudest), "{loudest}");
        // silence after the end is 8 decades under the loudest
        let top = out.iter().copied().fold(f32::MIN, f32::max);
        assert!((top - at(10, 2999) - 2.0).abs() < 1e-3);
    }

    #[test]
    fn silence_is_flat() {
        let out = LogMel::new(128).compute(&[]);
        assert!(out.iter().all(|v| *v == out[0]));
    }
}
