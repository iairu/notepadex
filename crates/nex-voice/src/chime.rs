//! The short sounds for somebody who joins or leaves a call.

use crate::RATE;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Chime {
    Joined,
    Left,
}

impl Chime {
    pub fn sound(self) -> Vec<f32> {
        let notes = match self {
            Chime::Joined => [587.33, 880.0],
            Chime::Left => [587.33, 440.0],
        };
        let length = RATE as usize * 3 / 10;
        let second = RATE as usize / 10;
        let mut out = vec![0.0; length + second];
        for (i, hz) in notes.into_iter().enumerate() {
            for (k, s) in out[i * second..][..length].iter_mut().enumerate() {
                let t = k as f32 / RATE as f32;
                // no click at the start, and it fades out
                let shape = (t * 200.0).min(1.0) * (-t * 16.0).exp();
                *s += (t * hz * std::f32::consts::TAU).sin() * shape * 0.12;
            }
        }
        out
    }
}
