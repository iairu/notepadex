//! The loudspeaker: two channels of sound, one sample of each after another.
//!
//! On Windows and macOS the system's default device (cpal). On Linux the
//! sound system's own player runs and is given the sound, as the microphone
//! does it: NotepadEX then needs no ALSA library.

/// Sound that is given this far ahead of what is heard, in seconds.
const AHEAD: f64 = 0.25;

pub use system::{Speaker, Stop};

#[cfg(any(windows, target_os = "macos"))]
mod system {
    use super::AHEAD;
    use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
    use cpal::{FromSample, SampleFormat, SizedSample};
    use std::collections::VecDeque;
    use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    #[derive(Default)]
    struct Queue {
        sound: VecDeque<[f32; 2]>,
        /// The frames that were played.
        played: u64,
        error: Option<String>,
    }

    /// Ends [`Speaker::write`] from another thread.
    #[derive(Clone, Default)]
    pub struct Stop(Arc<AtomicBool>);

    impl Stop {
        pub fn stop(&self) {
            self.0.store(true, Relaxed);
        }
    }

    pub struct Speaker {
        pub rate: u32,
        queue: Arc<Mutex<Queue>>,
        stop: Stop,
        // dropped with it: the sound stops
        _stream: cpal::Stream,
    }

    impl Speaker {
        pub fn open(stop: &Stop) -> Result<Speaker, String> {
            let device = cpal::default_host()
                .default_output_device()
                .ok_or("no loudspeaker was found")?;
            let config = device.default_output_config().map_err(explain)?;
            let queue = Arc::new(Mutex::new(Queue::default()));
            let c = &config.clone().into();
            let stream = match config.sample_format() {
                SampleFormat::F32 => play::<f32>(&device, c, &queue),
                SampleFormat::I16 => play::<i16>(&device, c, &queue),
                SampleFormat::I32 => play::<i32>(&device, c, &queue),
                SampleFormat::U16 => play::<u16>(&device, c, &queue),
                SampleFormat::U8 => play::<u8>(&device, c, &queue),
                other => Err(format!("the loudspeaker wants an unknown format ({other})")),
            }?;
            stream.play().map_err(explain)?;
            Ok(Speaker {
                rate: config.sample_rate().0,
                queue,
                stop: stop.clone(),
                _stream: stream,
            })
        }

        /// Gives it `sound`, and waits while it has enough. False once it
        /// was stopped.
        pub fn write(&mut self, sound: &[f32]) -> Result<bool, String> {
            let ahead = (f64::from(self.rate) * AHEAD) as usize;
            loop {
                if self.stop.0.load(Relaxed) {
                    return Ok(false);
                }
                let mut q = self.queue.lock().map_err(explain)?;
                if let Some(e) = q.error.take() {
                    return Err(e);
                }
                if q.sound.len() < ahead {
                    q.sound.extend(sound.chunks_exact(2).map(|c| [c[0], c[1]]));
                    return Ok(true);
                }
                drop(q);
                std::thread::sleep(Duration::from_millis(10));
            }
        }

        /// The seconds that were heard.
        pub fn played(&self) -> f64 {
            let played = self.queue.lock().map_or(0, |q| q.played);
            played as f64 / f64::from(self.rate)
        }

        /// Whether all that was given was heard.
        pub fn done(&mut self) -> bool {
            self.queue.lock().map_or(true, |q| q.sound.is_empty())
        }

        /// Nothing more is given.
        pub fn end(&mut self) {}
    }

    fn explain(e: impl std::fmt::Display) -> String {
        format!("the loudspeaker could not be used: {e}")
    }

    fn play<T>(
        device: &cpal::Device,
        config: &cpal::StreamConfig,
        queue: &Arc<Mutex<Queue>>,
    ) -> Result<cpal::Stream, String>
    where
        T: SizedSample + FromSample<f32>,
    {
        let channels = (config.channels as usize).max(1);
        let (sound, errors) = (queue.clone(), queue.clone());
        device
            .build_output_stream(
                config,
                move |out: &mut [T], _: &cpal::OutputCallbackInfo| {
                    let mut q = sound.lock().ok();
                    for frame in out.chunks_mut(channels) {
                        let next = q.as_mut().and_then(|q| {
                            let next = q.sound.pop_front()?;
                            q.played += 1;
                            Some(next)
                        });
                        let [l, r] = next.unwrap_or_default();
                        for (i, s) in frame.iter_mut().enumerate() {
                            // one channel: both; more than two: the front ones
                            *s = T::from_sample(match (channels, i) {
                                (1, _) => (l + r) / 2.0,
                                (_, 0) => l,
                                (_, 1) => r,
                                _ => 0.0,
                            });
                        }
                    }
                },
                move |e| {
                    if let Ok(mut q) = errors.lock() {
                        q.error = Some(explain(e));
                    }
                },
                None,
            )
            .map_err(explain)
    }
}

#[cfg(not(any(windows, target_os = "macos")))]
mod system {
    use super::AHEAD;
    use std::io::{Read, Write};
    use std::process::{Child, ChildStdin, Command, Stdio};
    use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};

    const RATE: u32 = 48_000;

    /// Ends [`Speaker::write`] from another thread.
    #[derive(Clone, Default)]
    pub struct Stop {
        stopped: Arc<AtomicBool>,
        child: Arc<Mutex<Option<Child>>>,
    }

    impl Stop {
        pub fn stop(&self) {
            self.stopped.store(true, Relaxed);
            // a player that is waited for ends, and what it was given with it
            if let Some(child) = self.child.lock().ok().and_then(|mut c| c.take()).as_mut() {
                let _ = child.kill();
                let _ = child.wait();
            }
        }
    }

    pub struct Speaker {
        pub rate: u32,
        stop: Stop,
        input: Option<ChildStdin>,
        /// When the first sound was given.
        since: Option<Instant>,
        given: u64,
    }

    impl Drop for Speaker {
        fn drop(&mut self) {
            self.stop.stop();
        }
    }

    /// The programs that play what they are given, best first.
    fn players() -> [(&'static str, &'static [&'static str]); 3] {
        [
            (
                "paplay",
                &[
                    "--raw",
                    "--format=s16le",
                    "--rate=48000",
                    "--channels=2",
                    "--latency-msec=60",
                ],
            ),
            (
                "pw-play",
                &["--raw", "--format=s16", "--rate=48000", "--channels=2", "-"],
            ),
            (
                "aplay",
                &["-q", "-t", "raw", "-f", "S16_LE", "-r", "48000", "-c", "2"],
            ),
        ]
    }

    impl Speaker {
        pub fn open(stop: &Stop) -> Result<Speaker, String> {
            let mut child = players()
                .into_iter()
                .find_map(|(program, args)| {
                    Command::new(program)
                        .args(args)
                        .stdin(Stdio::piped())
                        .stdout(Stdio::null())
                        .stderr(Stdio::piped())
                        .spawn()
                        .ok()
                })
                .ok_or(
                    "no sound player was found: install pulseaudio-utils (paplay), \
                     pipewire-bin (pw-play) or alsa-utils (aplay)",
                )?;
            let input = child.stdin.take();
            if let Ok(mut c) = stop.child.lock() {
                *c = Some(child);
            }
            if stop.stopped.load(Relaxed) {
                stop.stop();
            }
            Ok(Speaker {
                rate: RATE,
                stop: stop.clone(),
                input,
                since: None,
                given: 0,
            })
        }

        /// Gives it `sound`, and waits while it has enough. False once it
        /// was stopped.
        pub fn write(&mut self, sound: &[f32]) -> Result<bool, String> {
            // (the pipe alone would hold a third of a second and more)
            while self.given as f64 / f64::from(RATE) > self.clock() + AHEAD {
                if self.stop.stopped.load(Relaxed) {
                    return Ok(false);
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            if self.stop.stopped.load(Relaxed) {
                return Ok(false);
            }
            let bytes: Vec<u8> = sound
                .iter()
                .flat_map(|s| ((s.clamp(-1.0, 1.0) * 32767.0) as i16).to_le_bytes())
                .collect();
            let Some(input) = &mut self.input else {
                return Ok(false);
            };
            self.since.get_or_insert_with(Instant::now);
            self.given += sound.len() as u64 / 2;
            match input.write_all(&bytes) {
                Ok(()) => Ok(true),
                Err(_) if self.stop.stopped.load(Relaxed) => Ok(false),
                Err(e) => Err(self.why().unwrap_or_else(|| e.to_string())),
            }
        }

        /// What the player that ended had to say.
        fn why(&self) -> Option<String> {
            let mut child = self.stop.child.lock().ok()?.take()?;
            let mut text = String::new();
            let _ = child.kill();
            let _ = child.stderr.take()?.take(2000).read_to_string(&mut text);
            let _ = child.wait();
            let text = text.trim();
            (!text.is_empty()).then(|| format!("the loudspeaker could not be used: {text}"))
        }

        fn clock(&self) -> f64 {
            self.since.map_or(0.0, |s| s.elapsed().as_secs_f64())
        }

        /// The seconds that were heard.
        pub fn played(&self) -> f64 {
            self.clock().min(self.given as f64 / f64::from(RATE))
        }

        /// Whether all that was given was heard.
        pub fn done(&mut self) -> bool {
            let child = self.stop.child.lock().ok().map(|mut c| match c.as_mut() {
                Some(c) => !matches!(c.try_wait(), Ok(None)),
                None => true,
            });
            child.unwrap_or(true)
        }

        /// Nothing more is given.
        pub fn end(&mut self) {
            self.input = None;
        }
    }
}
