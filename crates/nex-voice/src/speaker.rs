//! The loudspeakers or headphones: sound with one channel at 16 kHz.
//!
//! On Windows and macOS they are opened through cpal. On Linux the player
//! of the sound system is run: `pacat` (PulseAudio and PipeWire), `pw-play`
//! (PipeWire) or `aplay` (ALSA), whichever is there.

pub use nex_speech::microphone::Device;

/// Loudspeakers that play until this is dropped.
pub struct Speaker(system::Open);

impl Speaker {
    /// Opens the ones with the id `device`, or the system's own choice.
    pub fn open(device: Option<&str>) -> Result<Speaker, String> {
        system::open(device).map(Speaker)
    }

    /// The samples given that are not played yet, as far as that is known.
    pub fn waiting(&self) -> usize {
        self.0.waiting()
    }

    pub fn play(&mut self, sound: &[f32]) -> Result<(), String> {
        self.0.play(sound)
    }
}

/// The loudspeakers there are. Slow on some systems: not for every frame.
pub fn devices() -> Vec<Device> {
    system::devices()
}

#[cfg(any(windows, target_os = "macos"))]
mod system {
    use super::Device;
    use crate::RATE;
    use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
    use cpal::{FromSample, SampleFormat, SizedSample};
    use nex_speech::resample::Resampler;
    use std::collections::VecDeque;
    use std::sync::mpsc::{channel, Sender};
    use std::sync::{Arc, Mutex};

    #[derive(Default)]
    struct Queue {
        sound: VecDeque<f32>,
        problem: Option<String>,
    }

    type Shared = Arc<Mutex<Queue>>;

    /// The thread that holds the stream ends when this is dropped: a
    /// stream must stay on the thread it was made on.
    pub struct Open {
        queue: Shared,
        _until: Sender<()>,
    }

    impl Open {
        pub fn waiting(&self) -> usize {
            self.queue.lock().unwrap().sound.len()
        }

        pub fn play(&mut self, sound: &[f32]) -> Result<(), String> {
            let mut q = self.queue.lock().unwrap();
            if let Some(why) = q.problem.take() {
                return Err(why);
            }
            // nobody takes it: a second is enough
            if q.sound.len() < RATE as usize {
                q.sound.extend(sound);
            }
            Ok(())
        }
    }

    pub fn open(device: Option<&str>) -> Result<Open, String> {
        let (_until, dropped) = channel::<()>();
        let queue = Shared::default();
        let (device, theirs) = (device.map(str::to_string), queue.clone());
        std::thread::spawn(move || match start(device.as_deref(), &theirs) {
            Ok(stream) => {
                // nothing is ever sent: an error once the sender is gone
                let _ = dropped.recv();
                drop(stream);
            }
            Err(e) => theirs.lock().unwrap().problem = Some(e),
        });
        Ok(Open { queue, _until })
    }

    fn explain(e: impl std::fmt::Display) -> String {
        format!("the loudspeakers could not be opened ({e})")
    }

    fn start(id: Option<&str>, queue: &Shared) -> Result<cpal::Stream, String> {
        let host = cpal::default_host();
        let chosen = id.and_then(|id| {
            let mut all = host.output_devices().ok()?;
            all.find(|d| d.name().is_ok_and(|n| n == id))
        });
        // one that was unplugged: the system's choice
        let device = chosen
            .or_else(|| host.default_output_device())
            .ok_or("no loudspeakers were found")?;
        let config = device.default_output_config().map_err(explain)?;
        let stream = match config.sample_format() {
            SampleFormat::F32 => run::<f32>(&device, &config.into(), queue),
            SampleFormat::I16 => run::<i16>(&device, &config.into(), queue),
            SampleFormat::I32 => run::<i32>(&device, &config.into(), queue),
            SampleFormat::U16 => run::<u16>(&device, &config.into(), queue),
            SampleFormat::U8 => run::<u8>(&device, &config.into(), queue),
            other => Err(format!("the loudspeakers play an unknown format ({other})")),
        }?;
        stream.play().map_err(explain)?;
        Ok(stream)
    }

    fn run<T>(
        device: &cpal::Device,
        config: &cpal::StreamConfig,
        queue: &Shared,
    ) -> Result<cpal::Stream, String>
    where
        T: SizedSample + FromSample<f32>,
    {
        let channels = (config.channels as usize).max(1);
        let rate = config.sample_rate.0;
        let mut resampler = Resampler::between(RATE, rate);
        let mut ready: VecDeque<f32> = VecDeque::new();
        let (mut taken, mut made) = (Vec::new(), Vec::new());
        let (sound, errors) = (queue.clone(), queue.clone());
        device
            .build_output_stream(
                config,
                move |out: &mut [T], _: &cpal::OutputCallbackInfo| {
                    let frames = out.len() / channels;
                    if ready.len() < frames {
                        let need = (frames - ready.len()) as u64 * RATE as u64 / rate as u64 + 2;
                        taken.clear();
                        if let Ok(mut q) = sound.lock() {
                            let n = q.sound.len().min(need as usize);
                            taken.extend(q.sound.drain(..n));
                        }
                        made.clear();
                        resampler.push(&taken, &mut made);
                        ready.extend(&made);
                    }
                    for frame in out.chunks_mut(channels) {
                        frame.fill(T::from_sample(ready.pop_front().unwrap_or(0.0)));
                    }
                },
                move |e| {
                    let why = match e {
                        cpal::StreamError::DeviceNotAvailable => {
                            "the loudspeakers were disconnected".to_string()
                        }
                        e => format!("the loudspeakers stopped working: {e}"),
                    };
                    if let Ok(mut q) = errors.lock() {
                        q.problem = Some(why);
                    }
                },
                None,
            )
            .map_err(explain)
    }

    pub fn devices() -> Vec<Device> {
        let Ok(all) = cpal::default_host().output_devices() else {
            return Vec::new();
        };
        all.filter_map(|d| {
            let name = d.name().ok()?;
            Some(Device {
                id: name.clone(),
                name,
            })
        })
        .collect()
    }
}

#[cfg(not(any(windows, target_os = "macos")))]
mod system {
    use super::Device;
    use std::io::{ErrorKind, Read, Write};
    use std::os::fd::AsRawFd;
    use std::process::{Child, ChildStdin, Command, Stdio};

    /// The player, which is stopped when this is dropped.
    pub struct Open {
        child: Child,
        to: ChildStdin,
    }

    impl Drop for Open {
        fn drop(&mut self) {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }

    /// The players and what makes each play 16-bit samples at 16 kHz in
    /// one channel from its input.
    fn players(device: Option<&str>) -> Vec<(&'static str, Vec<String>)> {
        let args = |all: &[&str], choose: &str| {
            let mut v: Vec<String> = all.iter().map(|s| s.to_string()).collect();
            if let Some(d) = device {
                v.push(format!("{choose}{d}"));
            }
            v
        };
        let mut pipewire = args(
            &[
                "--rate=16000",
                "--channels=1",
                "--format=s16",
                "--latency=40ms",
                "--raw",
            ],
            "--target=",
        );
        pipewire.push("-".into());
        vec![
            (
                "pacat",
                args(
                    &[
                        "--playback",
                        "--format=s16le",
                        "--rate=16000",
                        "--channels=1",
                        "--latency-msec=40",
                    ],
                    "--device=",
                ),
            ),
            ("pw-play", pipewire),
            (
                // knows no PulseAudio devices: its own default
                "aplay",
                [
                    "-q",
                    "-t",
                    "raw",
                    "-f",
                    "S16_LE",
                    "-r",
                    "16000",
                    "-c",
                    "1",
                    "--buffer-time=60000",
                ]
                .map(String::from)
                .to_vec(),
            ),
        ]
    }

    pub fn open(device: Option<&str>) -> Result<Open, String> {
        let mut child = players(device)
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
                "no sound player was found: install pulseaudio-utils (pacat), \
                 pipewire-bin (pw-play) or alsa-utils (aplay)",
            )?;
        let to = child.stdin.take().ok_or("the player has no input")?;
        // a player that stands still must not hold up the call
        let fd = to.as_raw_fd();
        // SAFETY: the descriptor is open, and only its flags change.
        unsafe {
            let flags = libc::fcntl(fd, libc::F_GETFL);
            libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK);
        }
        Ok(Open { child, to })
    }

    impl Open {
        /// What the player has not read yet.
        pub fn waiting(&self) -> usize {
            let mut bytes: libc::c_int = 0;
            // SAFETY: the descriptor is open, and FIONREAD writes one int.
            let ok = unsafe { libc::ioctl(self.to.as_raw_fd(), libc::FIONREAD, &mut bytes) };
            if ok == 0 {
                bytes.max(0) as usize / 2
            } else {
                0
            }
        }

        pub fn play(&mut self, sound: &[f32]) -> Result<(), String> {
            let bytes: Vec<u8> = sound
                .iter()
                .flat_map(|s| ((s.clamp(-1.0, 1.0) * 32767.0) as i16).to_le_bytes())
                .collect();
            // a write this small goes in whole or not at all
            match self.to.write(&bytes) {
                Ok(_) => Ok(()),
                Err(e) if e.kind() == ErrorKind::WouldBlock => Ok(()),
                Err(_) => {
                    // it ended by itself: say why
                    let _ = self.child.kill();
                    let mut why = String::new();
                    if let Some(e) = self.child.stderr.take() {
                        let _ = e.take(2000).read_to_string(&mut why);
                    }
                    let why = why.trim();
                    Err(if why.is_empty() {
                        "the loudspeakers were disconnected".to_string()
                    } else {
                        format!("the loudspeakers could not be used: {why}")
                    })
                }
            }
        }
    }

    pub fn devices() -> Vec<Device> {
        let list = Command::new("pactl")
            .args(["list", "sinks"])
            .env("LC_ALL", "C")
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output();
        match list {
            Ok(o) if o.status.success() => parse(&String::from_utf8_lossy(&o.stdout)),
            _ => Vec::new(),
        }
    }

    /// The loudspeakers of `pactl list sinks`.
    fn parse(list: &str) -> Vec<Device> {
        let mut out: Vec<Device> = Vec::new();
        for line in list.lines() {
            let line = line.trim();
            if let Some(id) = line.strip_prefix("Name: ") {
                out.push(Device {
                    id: id.into(),
                    name: id.into(),
                });
            } else if let (Some(name), Some(last)) =
                (line.strip_prefix("Description: "), out.last_mut())
            {
                last.name = name.into();
            }
        }
        out
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn lists_the_loudspeakers() {
            let list = "Sink #0\n\tState: RUNNING\n\tName: alsa_output.pci\n\
                \tDescription: Built-in Audio\n\tMonitor Source: alsa_output.pci.monitor\n";
            assert_eq!(
                parse(list),
                [Device {
                    id: "alsa_output.pci".into(),
                    name: "Built-in Audio".into()
                }]
            );
        }

        #[test]
        fn the_chosen_loudspeakers_are_asked_for() {
            let all = players(Some("box"));
            assert!(all[0].1.contains(&"--device=box".to_string()));
            assert!(all[1].1.contains(&"--target=box".to_string()));
            assert_eq!(all[1].1.last().unwrap(), "-");
            assert!(!players(None)[0].1.iter().any(|a| a.contains("--device")));
        }
    }
}
