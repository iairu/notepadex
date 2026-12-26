//! From the microphone to packets.

use crate::{loudness, FRAME, HEAD, LAST, MAX_PACKET};
use ropus::{Application, Bitrate, Channels, Encoder, Signal};
use std::collections::VecDeque;

/// Bits a second while somebody speaks.
const BITS: u32 = 24_000;
/// Nothing quieter than this counts as speech.
const QUIET: f32 = 0.004;
/// Speech is this much louder than the noise around it.
const ABOVE_NOISE: f32 = 3.0;
/// Packets sent on after the last loud one: the ends of words are quiet.
const LINGER: u32 = 15;
/// Packets kept from before the first loud one: so are the beginnings.
const BEFORE: usize = 3;

#[cfg(not(target_arch = "wasm32"))]
mod cleaner {
    use crate::STEP;
    use sonora::config::{AdaptiveDigital, EchoCanceller, GainController2, NoiseSuppression};
    use sonora::{AudioProcessing, Config, StreamConfig};

    /// Takes out echo and noise, and evens out how loud somebody is.
    pub struct Cleaner(AudioProcessing);

    impl Cleaner {
        pub fn new() -> Cleaner {
            let config = Config {
                echo_canceller: Some(EchoCanceller::default()),
                noise_suppression: Some(NoiseSuppression::default()),
                gain_controller2: Some(GainController2 {
                    adaptive_digital: Some(AdaptiveDigital {
                        max_gain_db: 24.0,
                        initial_gain_db: 6.0,
                        ..AdaptiveDigital::default()
                    }),
                    ..GainController2::default()
                }),
                ..Config::default()
            };
            let one = StreamConfig::new(crate::RATE, 1);
            Cleaner(
                AudioProcessing::builder()
                    .config(config)
                    .capture_config(one)
                    .render_config(one)
                    .build(),
            )
        }

        pub fn played(&mut self, step: &[f32]) {
            let mut out = [0.0; STEP];
            let _ = self.0.process_render_f32(&[step], &mut [&mut out]);
        }

        pub fn clean(&mut self, step: &[f32]) -> [f32; STEP] {
            let mut clean = [0.0; STEP];
            let _ = self.0.set_stream_delay_ms(60);
            if self
                .0
                .process_capture_f32(&[step], &mut [&mut clean])
                .is_err()
            {
                clean.copy_from_slice(step);
            }
            clean
        }
    }
}

/// The browser has done it already.
#[cfg(target_arch = "wasm32")]
mod cleaner {
    use crate::STEP;

    pub struct Cleaner;

    impl Cleaner {
        pub fn new() -> Cleaner {
            Cleaner
        }

        pub fn played(&mut self, _: &[f32]) {}

        pub fn clean(&mut self, step: &[f32]) -> [f32; STEP] {
            std::array::from_fn(|i| step.get(i).copied().unwrap_or(0.0))
        }
    }
}

pub struct Capture {
    cleaner: cleaner::Cleaner,
    encoder: Encoder,
    /// The step that waits for the other half of its frame.
    half: Vec<f32>,
    noise: f32,
    /// How many more packets are sent although it is quiet.
    linger: u32,
    /// Frames from before somebody spoke.
    before: VecDeque<Vec<f32>>,
    next: u16,
    pub loudness: f32,
}

impl Default for Capture {
    fn default() -> Capture {
        Capture::new()
    }
}

impl Capture {
    pub fn new() -> Capture {
        Capture {
            cleaner: cleaner::Cleaner::new(),
            encoder: Encoder::builder(crate::RATE, Channels::Mono, Application::Voip)
                .bitrate(Bitrate::Bits(BITS))
                .signal(Signal::Voice)
                .complexity(7)
                .build()
                .expect("Opus knows 16 kHz"),
            half: Vec::with_capacity(FRAME),
            noise: QUIET / ABOVE_NOISE,
            linger: 0,
            before: VecDeque::new(),
            next: 0,
            loudness: 0.0,
        }
    }

    /// What the loudspeakers play now, so that it is taken out of what the
    /// microphone hears.
    pub fn played(&mut self, step: &[f32]) {
        self.cleaner.played(step);
    }

    /// Somebody is speaking.
    pub fn speaking(&self) -> bool {
        self.linger > 0
    }

    /// The microphone was switched off: what comes next is a beginning.
    /// Returns the packet that ends what was being said.
    pub fn stop(&mut self) -> Option<Vec<u8>> {
        let spoke = std::mem::take(&mut self.linger) > 0;
        self.half.clear();
        self.before.clear();
        self.loudness = 0.0;
        if spoke {
            self.encode(&[0.0; FRAME], true)
        } else {
            None
        }
    }

    /// The next step of the microphone. Returns the packets there are to
    /// send: none while it is quiet, and several when somebody begins to
    /// speak, which also gives the others something to play at once.
    pub fn heard(&mut self, step: &[f32]) -> Vec<Vec<u8>> {
        let clean = self.cleaner.clean(step);
        self.half.extend_from_slice(&clean);
        if self.half.len() < FRAME {
            return Vec::new();
        }
        let frame = std::mem::replace(&mut self.half, Vec::with_capacity(FRAME));
        self.loudness = loudness(&frame);
        let loud = self.loudness > QUIET.max(self.noise * ABOVE_NOISE);
        // the noise is what is there between the words
        let pace = if self.loudness < self.noise {
            0.2
        } else {
            0.002
        };
        self.noise += (self.loudness - self.noise) * pace;
        let was = self.linger > 0;
        self.linger = if loud {
            LINGER
        } else {
            self.linger.saturating_sub(1)
        };
        self.before.push_back(frame);
        if self.linger > 0 || was {
            let last = self.linger == 0;
            return std::mem::take(&mut self.before)
                .into_iter()
                .filter_map(|f| self.encode(&f, last))
                .collect();
        }
        if self.before.len() > BEFORE {
            self.before.pop_front();
        }
        Vec::new()
    }

    fn encode(&mut self, frame: &[f32], last: bool) -> Option<Vec<u8>> {
        let mut packet = vec![0u8; MAX_PACKET];
        let len = self.encoder.encode_float(frame, &mut packet[HEAD..]).ok()?;
        packet.truncate(HEAD + len);
        packet[0] = if last { LAST } else { 0 };
        packet[1..HEAD].copy_from_slice(&self.next.to_le_bytes());
        self.next = self.next.wrapping_add(1);
        Some(packet)
    }
}
