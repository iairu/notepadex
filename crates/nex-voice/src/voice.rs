//! From packets to the voice of one of the others.

use crate::{loudness, FRAME, HEAD, LAST, MAX_PACKET, STEP};
use ropus::{Channels, DecodeMode, Decoder};
use std::collections::VecDeque;

/// The packets waited for before somebody's voice begins: at least, and at
/// most when they arrive very irregularly.
const LEAST: usize = 2;
const MOST: usize = 12;
/// Packets that are guessed when they are late or lost.
const GUESSED: u16 = 3;
/// After so many packets in time, less is waited for again (10 seconds).
const STEADY: u32 = 500;
/// No more than this is ever kept (2 seconds): what is older is skipped.
const FULL: usize = 100;

struct Packet {
    last: bool,
    number: u16,
    sound: Vec<u8>,
}

pub struct Voice {
    decoder: Decoder,
    waiting: VecDeque<Packet>,
    ready: VecDeque<f32>,
    playing: bool,
    /// Steps since the first of the waiting packets arrived.
    since: usize,
    /// How many packets are waited for.
    patience: usize,
    steady: u32,
    /// The number the next packet should have.
    next: Option<u16>,
    guessed: u16,
}

impl Default for Voice {
    fn default() -> Voice {
        Voice::new()
    }
}

impl Voice {
    pub fn new() -> Voice {
        Voice {
            decoder: Decoder::new(crate::RATE, Channels::Mono).expect("Opus knows 16 kHz"),
            waiting: VecDeque::new(),
            ready: VecDeque::new(),
            playing: false,
            since: 0,
            patience: LEAST,
            steady: 0,
            next: None,
            guessed: 0,
        }
    }

    /// The voice is heard at the moment.
    pub fn speaking(&self) -> bool {
        self.playing
    }

    pub fn arrived(&mut self, packet: &[u8]) {
        if packet.len() <= HEAD || packet.len() > MAX_PACKET {
            return;
        }
        if self.waiting.is_empty() {
            self.since = 0;
        }
        self.waiting.push_back(Packet {
            last: packet[0] & LAST != 0,
            number: u16::from_le_bytes([packet[1], packet[2]]),
            sound: packet[HEAD..].to_vec(),
        });
        while self.waiting.len() > FULL {
            self.waiting.pop_front();
        }
    }

    /// The next step of the voice, or silence.
    pub fn play(&mut self, out: &mut [f32; STEP]) {
        self.since += 1;
        if !self.playing {
            let enough = self.waiting.len() >= self.patience
                || self.waiting.iter().any(|p| p.last)
                || self.since > 2 * self.patience;
            if self.waiting.is_empty() || !enough {
                out.fill(0.0);
                return;
            }
            self.playing = true;
        }
        while self.ready.len() < STEP {
            if !self.more() {
                break;
            }
        }
        for s in out.iter_mut() {
            *s = self.ready.pop_front().unwrap_or(0.0);
        }
    }

    /// Makes more sound; false when the voice stops here.
    fn more(&mut self) -> bool {
        if !self.playing {
            return false;
        }
        let Some(p) = self.waiting.front() else {
            // late: a short gap is filled with what may have been said
            if self.guessed < GUESSED && self.next.is_some() {
                self.guessed += 1;
                self.guess();
                return true;
            }
            self.playing = false;
            self.guessed = 0;
            self.steady = 0;
            self.patience = (self.patience + 2).min(MOST);
            return false;
        };
        let lost = self.next.map_or(0, |n| p.number.wrapping_sub(n));
        if (1..=GUESSED).contains(&lost) && self.guessed == 0 {
            self.next = self.next.map(|n| n.wrapping_add(1));
            self.guess();
            return true;
        }
        let p = self.waiting.pop_front().expect("looked at above");
        self.next = (!p.last).then(|| p.number.wrapping_add(1));
        self.guessed = 0;
        self.steady += 1;
        if self.steady > STEADY {
            self.steady = 0;
            self.patience = (self.patience - 1).max(LEAST);
        }
        let mut sound = [0.0f32; 6 * FRAME];
        let n = self
            .decoder
            .decode_float(&p.sound, &mut sound, DecodeMode::Normal)
            .unwrap_or(0);
        // too much waits (the connection stood still for a while): catch
        // up in the pauses between the words, and if need be in them
        let behind = self.waiting.len().saturating_sub(self.patience);
        let pause = behind > 3 && loudness(&sound[..n]) < 0.01;
        if !pause && behind < 15 {
            self.ready.extend(&sound[..n]);
        }
        if p.last {
            self.playing = !self.waiting.is_empty();
        }
        true
    }

    fn guess(&mut self) {
        let mut sound = [0.0f32; FRAME];
        let n = self
            .decoder
            .decode_float(&[], &mut sound, DecodeMode::Normal)
            .unwrap_or(0);
        self.ready.extend(&sound[..n]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::capture::Capture;
    use crate::tests::talk;

    /// Packets of somebody who speaks without a pause.
    fn packets(seconds: f32) -> Vec<Vec<u8>> {
        let mut c = Capture::new();
        talk(140.0, seconds)
            .as_chunks::<STEP>()
            .0
            .iter()
            .flat_map(|s| c.heard(s))
            .collect()
    }

    /// The steps with sound in them, of those from `from` on.
    fn steps(v: &mut Voice, n: usize) -> usize {
        let mut out = [0.0; STEP];
        (0..n)
            .filter(|_| {
                v.play(&mut out);
                loudness(&out) > 0.001
            })
            .count()
    }

    #[test]
    fn irregular_packets_are_evened_out() {
        let all = packets(8.0);
        let mut v = Voice::new();
        let mut stops = 0;
        // they come in heaps of four
        for (i, heap) in all.chunks(4).enumerate() {
            heap.iter().for_each(|p| v.arrived(p));
            for _ in 0..8 {
                let was = v.speaking();
                steps(&mut v, 1);
                stops += usize::from(i > 20 && was && !v.speaking());
            }
        }
        assert_eq!(stops, 0);
    }

    #[test]
    fn a_long_wait_is_caught_up() {
        let all = packets(12.0);
        let (first, rest) = all.split_at(50);
        let mut v = Voice::new();
        first.iter().for_each(|p| v.arrived(p));
        steps(&mut v, 100);
        // nothing for a second, then everything at once, then as usual
        steps(&mut v, 100);
        let (late, usual) = rest.split_at(50);
        late.iter().for_each(|p| v.arrived(p));
        for p in usual {
            v.arrived(p);
            steps(&mut v, 2);
        }
        assert!(v.waiting.len() < 20, "{}", v.waiting.len());
    }

    #[test]
    fn nonsense_is_no_panic() {
        let mut v = Voice::new();
        let mut seed = 7u32;
        for len in 0..400usize {
            let mut p: Vec<u8> = (0..len % 90)
                .map(|_| {
                    seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                    (seed >> 24) as u8
                })
                .collect();
            if let Some(b) = p.first_mut() {
                *b &= 1;
            }
            v.arrived(&p);
            steps(&mut v, 3);
        }
    }
}
