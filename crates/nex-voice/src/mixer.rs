//! The voices of all the others, as one sound.

use crate::voice::Voice;
use crate::{Chime, Who, STEP};
use std::collections::{BTreeMap, BTreeSet, VecDeque};

#[derive(Default)]
pub struct Mixer {
    voices: BTreeMap<Who, Voice>,
    /// Those who are not played.
    quiet: BTreeSet<Who>,
    /// Nobody is.
    deafened: bool,
    chimes: VecDeque<f32>,
}

impl Mixer {
    pub fn new(deafened: bool) -> Mixer {
        Mixer {
            deafened,
            ..Mixer::default()
        }
    }

    pub fn arrived(&mut self, who: Who, packet: &[u8]) {
        if !self.deafened && !self.quiet.contains(&who) {
            self.voices.entry(who).or_default().arrived(packet);
        }
    }

    pub fn deafen(&mut self, on: bool) {
        self.deafened = on;
        self.voices.clear();
    }

    pub fn quiet(&mut self, who: Who, on: bool) {
        if on {
            self.quiet.insert(who);
            self.voices.remove(&who);
        } else {
            self.quiet.remove(&who);
        }
    }

    /// Somebody left the call.
    pub fn forget(&mut self, who: Who) {
        self.voices.remove(&who);
        self.quiet.remove(&who);
    }

    /// The others have other numbers from now on.
    pub fn again(&mut self) {
        self.voices.clear();
        self.quiet.clear();
    }

    pub fn chime(&mut self, chime: Chime) {
        if self.chimes.is_empty() {
            self.chimes.extend(chime.sound());
        }
    }

    /// Who is heard at the moment.
    pub fn speaking(&self) -> BTreeSet<Who> {
        let voices = self.voices.iter();
        voices.filter(|v| v.1.speaking()).map(|v| *v.0).collect()
    }

    /// The next step of all of them.
    pub fn play(&mut self) -> [f32; STEP] {
        let mut all = [0.0f32; STEP];
        let mut one = [0.0f32; STEP];
        for voice in self.voices.values_mut() {
            voice.play(&mut one);
            all.iter_mut().zip(&one).for_each(|(a, b)| *a += b);
        }
        for s in &mut all {
            *s += self.chimes.pop_front().unwrap_or(0.0);
            // several at once are not clipped, but pressed together
            if s.abs() > 0.7 {
                *s = s.signum() * (0.7 + 0.3 * ((s.abs() - 0.7) / 0.3).tanh());
            }
        }
        all
    }
}
