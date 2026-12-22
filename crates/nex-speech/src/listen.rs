//! Cuts what the microphone hears into utterances: speech between two
//! pauses, which is what is written down at a time.

use crate::SAMPLE_RATE;
use std::collections::VecDeque;

/// 20 milliseconds.
const FRAME: usize = SAMPLE_RATE as usize / 50;
/// Kept before the first loud frame, so soft beginnings are not lost.
const LEAD: usize = 15;
/// Loud frames that make speech, of the last few.
const ONSET: usize = 4;
const ONSET_OF: usize = 7;
/// An utterance with less than this many loud frames is a click or a cough.
const SHORTEST: usize = 9;
/// Longer ones are cut: the models hear 30 seconds at a time.
const LONGEST: usize = 27 * 50;
/// Never quieter than this, whatever the room is like.
const FAINT: f32 = 0.003;

pub struct Listener {
    /// Silent frames that end an utterance.
    pause: usize,
    rest: Vec<f32>,
    /// The frames before speech starts.
    lead: VecDeque<(Vec<f32>, bool)>,
    speech: Vec<f32>,
    /// The loudness of each frame of `speech`.
    levels: Vec<f32>,
    speaking: bool,
    loud: usize,
    silent: usize,
    /// How loud the room is without speech.
    room: f32,
    level: f32,
    /// Frames since speech was last heard.
    quiet: usize,
}

impl Listener {
    /// `pause`: the seconds of silence that end an utterance.
    pub fn new(pause: f32) -> Listener {
        Listener {
            pause: ((pause * 50.0) as usize).clamp(10, 250),
            rest: Vec::new(),
            lead: VecDeque::new(),
            speech: Vec::new(),
            levels: Vec::new(),
            speaking: false,
            loud: 0,
            silent: 0,
            room: FAINT / 2.0,
            level: 0.0,
            quiet: 0,
        }
    }

    /// Whether someone is speaking.
    pub fn speaking(&self) -> bool {
        self.speaking
    }

    /// How loud it is, from 0 to 1, for a meter.
    pub fn level(&self) -> f32 {
        // from -60 dB to -10 dB
        ((20.0 * self.level.max(1e-6).log10() + 60.0) / 50.0).clamp(0.0, 1.0)
    }

    /// The seconds since speech was last heard.
    pub fn quiet_for(&self) -> f32 {
        self.quiet as f32 / 50.0
    }

    /// Hears `samples`; gives back the utterances that ended in them.
    pub fn push(&mut self, samples: &[f32]) -> Vec<Vec<f32>> {
        let mut out = Vec::new();
        self.rest.extend_from_slice(samples);
        let rest = std::mem::take(&mut self.rest);
        let mut frames = rest.chunks_exact(FRAME);
        for frame in &mut frames {
            out.extend(self.frame(frame));
        }
        self.rest = frames.remainder().to_vec();
        out
    }

    fn frame(&mut self, frame: &[f32]) -> Option<Vec<f32>> {
        let mean = frame.iter().sum::<f32>() / FRAME as f32;
        let power = frame.iter().map(|x| (x - mean).powi(2)).sum::<f32>() / FRAME as f32;
        let level = power.sqrt();
        self.level = self.level * 0.6 + level * 0.4;
        // the room is known quickly when it falls silent, and slowly when it
        // gets louder, or speech would be taken for it
        if level < self.room {
            self.room += (level - self.room) * 0.3;
        } else {
            self.room = (self.room * 1.004).min(0.03);
        }
        self.room = self.room.max(1e-5);
        // speech goes on more quietly than it starts
        let over = if self.speaking { 2.2 } else { 3.2 };
        let loud = level > (self.room * over).max(FAINT);
        if loud {
            self.quiet = 0;
        } else {
            self.quiet += 1;
        }
        if !self.speaking {
            self.lead.push_back((frame.to_vec(), loud));
            if self.lead.len() > LEAD {
                self.lead.pop_front();
            }
            let recent = self.lead.iter().rev().take(ONSET_OF);
            let onset = recent.filter(|(_, l)| *l).count();
            if onset >= ONSET {
                self.speaking = true;
                self.loud = onset;
                self.silent = 0;
                for (f, _) in self.lead.drain(..) {
                    self.speech.extend(f);
                    self.levels.push(level);
                }
            }
            return None;
        }
        self.speech.extend_from_slice(frame);
        self.levels.push(level);
        if loud {
            self.loud += 1;
            self.silent = 0;
        } else {
            self.silent += 1;
        }
        if self.silent >= self.pause {
            return self.finish();
        }
        if self.levels.len() >= LONGEST {
            // at the quietest place of the last seconds: between two words
            let tail = LONGEST - 5 * 50;
            let quietest = (tail..self.levels.len())
                .min_by(|a, b| self.levels[*a].total_cmp(&self.levels[*b]))
                .unwrap_or(tail);
            let rest = self.speech.split_off(quietest * FRAME);
            let levels = self.levels.split_off(quietest);
            let done = std::mem::replace(&mut self.speech, rest);
            self.levels = levels;
            // enough was said: the rest counts as speech whatever is in it
            self.loud = SHORTEST;
            return Some(done);
        }
        None
    }

    /// The utterance so far, ended now.
    pub fn finish(&mut self) -> Option<Vec<f32>> {
        let speech = std::mem::take(&mut self.speech);
        self.levels.clear();
        self.speaking = false;
        self.silent = 0;
        let loud = std::mem::take(&mut self.loud);
        (loud >= SHORTEST).then_some(speech)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `seconds` of noise as loud as `level`.
    fn noise(seconds: f32, level: f32) -> Vec<f32> {
        let mut x = 0x1234_5678u32;
        (0..(seconds * SAMPLE_RATE as f32) as usize)
            .map(|_| {
                x ^= x << 13;
                x ^= x >> 17;
                x ^= x << 5;
                (x as f32 / u32::MAX as f32 - 0.5) * 3.46 * level
            })
            .collect()
    }

    fn seconds(s: &[f32]) -> f32 {
        s.len() as f32 / SAMPLE_RATE as f32
    }

    #[test]
    fn speech_between_pauses() {
        let mut l = Listener::new(0.6);
        let mut out = Vec::new();
        for (s, level) in [
            (1.0, 0.001),
            (2.0, 0.1),
            (1.0, 0.001),
            (1.5, 0.1),
            (0.3, 0.001),
        ] {
            // as a microphone gives it, in odd pieces
            for piece in noise(s, level).chunks(777) {
                out.extend(l.push(piece));
            }
        }
        assert_eq!(out.len(), 1);
        // with a little before it, and the pause after
        assert!(
            (2.5..3.0).contains(&seconds(&out[0])),
            "{}",
            seconds(&out[0])
        );
        assert!(l.speaking());
        let last = l.finish().unwrap();
        assert!((1.8..2.2).contains(&seconds(&last)), "{}", seconds(&last));
        assert!(!l.speaking() && l.finish().is_none());
    }

    #[test]
    fn a_noisy_room_is_not_speech() {
        let mut l = Listener::new(0.6);
        l.push(&noise(4.0, 0.002));
        assert!(l.push(&noise(20.0, 0.004)).is_empty());
        assert!(!l.speaking());
        assert!(l.quiet_for() > 10.0);
        // but speech over it is
        l.push(&noise(1.0, 0.08));
        assert!(l.speaking() && l.quiet_for() < 0.1);
    }

    #[test]
    fn a_click_is_not_speech() {
        let mut l = Listener::new(0.6);
        l.push(&noise(1.0, 0.0005));
        l.push(&noise(0.1, 0.3));
        assert!(l.push(&noise(2.0, 0.0005)).is_empty());
        assert!(!l.speaking());
    }

    #[test]
    fn long_speech_is_cut_where_it_is_quiet() {
        let mut l = Listener::new(0.8);
        let mut sound = noise(1.0, 0.001);
        sound.extend(noise(24.0, 0.1));
        // a breath, too short to be a pause
        sound.extend(noise(0.2, 0.001));
        sound.extend(noise(6.0, 0.1));
        let out = l.push(&sound);
        assert_eq!(out.len(), 1);
        assert!(
            (24.0..24.6).contains(&seconds(&out[0])),
            "{}",
            seconds(&out[0])
        );
        assert!(l.speaking());
    }

    #[test]
    fn the_meter() {
        let mut l = Listener::new(0.6);
        assert_eq!(l.level(), 0.0);
        l.push(&noise(0.5, 0.1));
        assert!((0.7..0.9).contains(&l.level()), "{}", l.level());
    }
}
