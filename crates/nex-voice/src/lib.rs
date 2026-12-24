//! Voice calls, without the way the sound takes: what the microphone hears
//! becomes small packets ([`Call`] hands them to whoever sends them), and
//! the packets of the others become sound.
//!
//! - [`call`] is the thread that does it, a hundredth of a second at a
//!   time.
//! - [`capture`] cleans the microphone's sound (echo, noise, volume), leaves
//!   out the silence and encodes the rest with Opus.
//! - [`voice`] is one of the others: a short buffer that evens out how
//!   irregularly packets arrive, and the decoder.
//! - [`speaker`] plays, and [`chime`] makes the sounds for joining and
//!   leaving.
//!
//! All sound here has one channel at 16 kHz, which holds all of a voice.

pub mod call;
pub mod capture;
pub mod chime;
pub mod speaker;
pub mod voice;

pub use call::{Call, Incoming, Options, Status};
pub use chime::Chime;
pub use nex_speech::microphone::{devices as microphones, Device};
pub use speaker::devices as speakers;

/// Samples a second.
pub const RATE: u32 = nex_speech::SAMPLE_RATE;
/// The samples of a step: a hundredth of a second.
pub const STEP: usize = RATE as usize / 100;
/// The samples of a packet.
pub const FRAME: usize = 2 * STEP;
/// The largest packet: its head and what Opus makes of a frame.
pub const MAX_PACKET: usize = HEAD + 1275;

/// In front of the sound: whether it is the last of what is said for now,
/// and a number that counts up.
const HEAD: usize = 3;
const LAST: u8 = 1;

/// How loud a piece of sound is (root mean square, 1 is the loudest).
fn loudness(sound: &[f32]) -> f32 {
    let sum: f32 = sound.iter().map(|s| s * s).sum();
    (sum / sound.len().max(1) as f32).sqrt()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Something like speech: a buzz whose loudness goes up and down three
    /// times a second.
    pub fn talk(hz: f32, seconds: f32) -> Vec<f32> {
        (0..(seconds * RATE as f32) as usize)
            .map(|i| {
                let t = i as f32 / RATE as f32;
                let syllable = (t * 3.0 * std::f32::consts::PI).sin().abs();
                let voice: f32 = (1..8)
                    .map(|k| (t * hz * k as f32 * std::f32::consts::TAU).sin() / k as f32)
                    .sum();
                voice * syllable * 0.15
            })
            .collect()
    }

    #[test]
    fn a_voice_arrives() {
        let mut capture = capture::Capture::new();
        let mut voice = voice::Voice::new();
        let (said, mut heard, mut bytes) = (talk(140.0, 4.0), Vec::new(), 0);
        for step in said.as_chunks::<STEP>().0 {
            capture.played(&[0.0; STEP]);
            for packet in capture.heard(step) {
                assert!(packet.len() <= MAX_PACKET);
                bytes += packet.len();
                voice.arrived(&packet);
            }
            let mut out = [0.0; STEP];
            voice.play(&mut out);
            heard.extend(out);
        }
        // as loud as a voice, from beginning to end, in few bytes
        for second in heard.as_chunks::<{ RATE as usize }>().0 {
            assert!(loudness(second) > 0.02, "{}", loudness(second));
        }
        assert!((4_000..20_000).contains(&bytes), "{bytes}");
    }

    #[test]
    fn silence_is_not_sent() {
        let mut capture = capture::Capture::new();
        let mut seed = 1u32;
        // the hum of a quiet room
        let sent = (0..500)
            .map(|_| {
                let hum: Vec<f32> = (0..STEP)
                    .map(|_| {
                        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                        (seed >> 16) as f32 / 65536.0 * 0.002 - 0.001
                    })
                    .collect();
                capture.heard(&hum).len()
            })
            .sum::<usize>();
        assert!(sent < 25, "{sent}");
    }

    /// The others do not hear themselves when their voice comes out of the
    /// loudspeakers and into the microphone.
    #[test]
    fn no_echo() {
        let mut capture = capture::Capture::new();
        let far = talk(170.0, 12.0);
        // 60 ms later, at a third of the loudness
        let late = 6 * STEP;
        let mut sent = 0;
        for (i, step) in far.as_chunks::<STEP>().0.iter().enumerate() {
            capture.played(step);
            let echo: Vec<f32> = (0..STEP)
                .map(|k| {
                    let at = (i * STEP + k).checked_sub(late);
                    at.map_or(0.0, |at| far[at] * 0.3)
                })
                .collect();
            let packets = capture.heard(&echo).len();
            // it learns the room in the first seconds
            sent += if i > 400 { packets } else { 0 };
        }
        assert!(sent < 40, "{sent} of 400 packets");
    }
}
