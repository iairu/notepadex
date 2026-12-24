//! The microphone, as 16 kHz sound with one channel.
//!
//! On Windows and macOS it is opened through cpal (WASAPI, CoreAudio). On
//! Linux the recorder of the sound system is run: `parec` (PulseAudio and
//! PipeWire), `pw-record` (PipeWire) or `arecord` (ALSA), whichever is
//! there.

use std::sync::mpsc::{Receiver, TryRecvError};

/// A microphone that is listened to until this is dropped.
pub struct Microphone {
    sound: Receiver<Result<Vec<f32>, String>>,
    /// Why it ended, until that is told.
    ended: std::cell::RefCell<Option<String>>,
    _open: system::Open,
}

/// One to choose from: what to open it by, and its name for people.
#[derive(Debug, Clone, PartialEq)]
pub struct Device {
    pub id: String,
    pub name: String,
}

impl Microphone {
    /// Opens the microphone with the id `device`, or the system's own
    /// choice. A microphone that turns out not to work tells so in
    /// [`Microphone::read`].
    pub fn open(device: Option<&str>) -> Result<Microphone, String> {
        let (send, sound) = std::sync::mpsc::channel();
        Ok(Microphone {
            _open: system::open(device, send)?,
            sound,
            ended: Default::default(),
        })
    }

    /// What was heard since the last call. When the microphone ended, the
    /// last of it comes first, then why.
    pub fn read(&self) -> Result<Vec<f32>, String> {
        if let Some(e) = self.ended.take() {
            return Err(e);
        }
        let mut out = Vec::new();
        let why = loop {
            match self.sound.try_recv() {
                Ok(Ok(piece)) => out.extend(piece),
                Ok(Err(e)) => break e,
                Err(TryRecvError::Empty) => return Ok(out),
                Err(TryRecvError::Disconnected) => break "the microphone was disconnected".into(),
            }
        };
        if out.is_empty() {
            return Err(why);
        }
        self.ended.replace(Some(why));
        Ok(out)
    }
}

/// The microphones there are. Slow on some systems: not for every frame.
pub fn devices() -> Vec<Device> {
    system::devices()
}

#[cfg(any(windows, target_os = "macos"))]
mod system {
    use super::Device;
    use crate::resample::Resampler;
    use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
    use cpal::{FromSample, Sample as _, SampleFormat, SizedSample};
    use std::sync::mpsc::{channel, Sender};

    type Sound = Sender<Result<Vec<f32>, String>>;

    /// The thread that holds the stream ends when this is dropped: a
    /// stream must stay on the thread it was made on.
    pub struct Open {
        _until: Sender<()>,
    }

    pub fn open(device: Option<&str>, send: Sound) -> Result<Open, String> {
        let (_until, dropped) = channel::<()>();
        let device = device.map(str::to_string);
        std::thread::spawn(move || match start(device.as_deref(), &send) {
            Ok(stream) => {
                // nothing is ever sent: an error once the sender is gone
                let _ = dropped.recv();
                drop(stream);
            }
            Err(e) => {
                let _ = send.send(Err(e));
            }
        });
        Ok(Open { _until })
    }

    fn start(id: Option<&str>, send: &Sound) -> Result<cpal::Stream, String> {
        let host = cpal::default_host();
        let chosen = id.and_then(|id| {
            let mut all = host.input_devices().ok()?;
            all.find(|d| d.name().is_ok_and(|n| n == id))
        });
        // one that was unplugged: the system's choice
        let device = chosen
            .or_else(|| host.default_input_device())
            .ok_or("no microphone was found")?;
        let config = device.default_input_config().map_err(explain)?;
        let stream = match config.sample_format() {
            SampleFormat::F32 => listen::<f32>(&device, &config.into(), send),
            SampleFormat::I16 => listen::<i16>(&device, &config.into(), send),
            SampleFormat::I32 => listen::<i32>(&device, &config.into(), send),
            SampleFormat::U16 => listen::<u16>(&device, &config.into(), send),
            SampleFormat::U8 => listen::<u8>(&device, &config.into(), send),
            other => Err(format!(
                "the microphone records in an unknown format ({other})"
            )),
        }?;
        stream.play().map_err(explain)?;
        Ok(stream)
    }

    /// The systems do not tell a microphone that is not allowed from one
    /// that is broken, so both are named.
    fn explain(e: impl std::fmt::Display) -> String {
        let allowed = if cfg!(windows) {
            "Settings > Privacy & security > Microphone"
        } else {
            "System Settings > Privacy & Security > Microphone"
        };
        format!("the microphone could not be opened ({e}). Is NotepadEX allowed to use it in {allowed}?")
    }

    fn listen<T>(
        device: &cpal::Device,
        config: &cpal::StreamConfig,
        send: &Sound,
    ) -> Result<cpal::Stream, String>
    where
        T: SizedSample,
        f32: FromSample<T>,
    {
        let channels = (config.channels as usize).max(1);
        let mut resampler = Resampler::new(config.sample_rate.0);
        let mut mono = Vec::new();
        let (sound, errors) = (send.clone(), send.clone());
        device
            .build_input_stream(
                config,
                move |data: &[T], _: &cpal::InputCallbackInfo| {
                    mono.clear();
                    mono.extend(data.chunks_exact(channels).map(|c| {
                        let sum: f32 = c.iter().map(|s| f32::from_sample(*s)).sum();
                        sum / channels as f32
                    }));
                    let mut out = Vec::with_capacity(mono.len());
                    resampler.push(&mono, &mut out);
                    let _ = sound.send(Ok(out));
                },
                move |e| {
                    let _ = errors.send(Err(match e {
                        cpal::StreamError::DeviceNotAvailable => {
                            "the microphone was disconnected".to_string()
                        }
                        e => format!("the microphone stopped working: {e}"),
                    }));
                },
                None,
            )
            .map_err(explain)
    }

    pub fn devices() -> Vec<Device> {
        let Ok(all) = cpal::default_host().input_devices() else {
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
    use std::io::Read;
    use std::process::{Child, Command, Stdio};
    use std::sync::mpsc::Sender;
    use std::sync::{Arc, Mutex};

    /// The recorder, which is stopped when this is dropped.
    pub struct Open(Arc<Mutex<Child>>);

    impl Drop for Open {
        fn drop(&mut self) {
            if let Ok(mut child) = self.0.lock() {
                let _ = child.kill();
                let _ = child.wait();
            }
        }
    }

    /// The recorders and what makes each write 16-bit samples at 16 kHz in
    /// one channel to its output.
    fn recorders(device: Option<&str>) -> Vec<(&'static str, Vec<String>)> {
        let args = |all: &[&str], choose: &str| {
            let mut v: Vec<String> = all.iter().map(|s| s.to_string()).collect();
            if let Some(d) = device {
                v.push(format!("{choose}{d}"));
            }
            v
        };
        let mut pipewire = args(
            &["--rate=16000", "--channels=1", "--format=s16", "--raw"],
            "--target=",
        );
        pipewire.push("-".into());
        vec![
            (
                "parec",
                args(
                    &[
                        "--format=s16le",
                        "--rate=16000",
                        "--channels=1",
                        "--latency-msec=40",
                    ],
                    "--device=",
                ),
            ),
            ("pw-record", pipewire),
            (
                // knows no PulseAudio devices: its own default
                "arecord",
                ["-q", "-t", "raw", "-f", "S16_LE", "-r", "16000", "-c", "1"]
                    .map(String::from)
                    .to_vec(),
            ),
        ]
    }

    pub fn open(
        device: Option<&str>,
        send: Sender<Result<Vec<f32>, String>>,
    ) -> Result<Open, String> {
        let mut child = recorders(device)
            .into_iter()
            .find_map(|(program, args)| {
                Command::new(program)
                    .args(args)
                    .stdin(Stdio::null())
                    .stdout(Stdio::piped())
                    .stderr(Stdio::piped())
                    .spawn()
                    .ok()
            })
            .ok_or(
                "no sound recorder was found: install pulseaudio-utils (parec), \
                 pipewire-bin (pw-record) or alsa-utils (arecord)",
            )?;
        let mut out = child.stdout.take().ok_or("the recorder has no output")?;
        let errors = child.stderr.take();
        std::thread::spawn(move || {
            let mut buffer = [0u8; 4096];
            let mut odd: Option<u8> = None;
            while let Ok(n @ 1..) = out.read(&mut buffer) {
                let bytes = odd.take().into_iter().chain(buffer[..n].iter().copied());
                let mut samples = Vec::with_capacity(n / 2 + 1);
                let mut low = None;
                for b in bytes {
                    match low.take() {
                        None => low = Some(b),
                        Some(l) => samples.push(i16::from_le_bytes([l, b]) as f32 / 32768.0),
                    }
                }
                odd = low;
                if send.send(Ok(samples)).is_err() {
                    return;
                }
            }
            // it ended by itself: say why
            let mut why = String::new();
            if let Some(e) = errors {
                let _ = e.take(2000).read_to_string(&mut why);
            }
            let why = why.trim();
            let _ = send.send(Err(if why.is_empty() {
                "the microphone was disconnected".to_string()
            } else {
                format!("the microphone could not be used: {why}")
            }));
        });
        Ok(Open(Arc::new(Mutex::new(child))))
    }

    pub fn devices() -> Vec<Device> {
        let list = Command::new("pactl")
            .args(["list", "sources"])
            .env("LC_ALL", "C")
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output();
        match list {
            Ok(o) if o.status.success() => parse(&String::from_utf8_lossy(&o.stdout)),
            _ => Vec::new(),
        }
    }

    /// The microphones of `pactl list sources`, without the "monitors",
    /// which hear what is played.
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
        out.retain(|d| !d.id.ends_with(".monitor"));
        out
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn lists_the_microphones() {
            let list = "Source #1\n\tState: SUSPENDED\n\tName: alsa_output.pci.monitor\n\
                \tDescription: Monitor of Built-in Audio\n\nSource #2\n\
                \tName: alsa_input.usb\n\tDescription: USB Microphone\n";
            assert_eq!(
                parse(list),
                [Device {
                    id: "alsa_input.usb".into(),
                    name: "USB Microphone".into()
                }]
            );
        }

        #[test]
        fn the_chosen_microphone_is_asked_for() {
            let all = recorders(Some("mic"));
            assert!(all[0].1.contains(&"--device=mic".to_string()));
            assert!(all[1].1.contains(&"--target=mic".to_string()));
            assert_eq!(all[1].1.last().unwrap(), "-");
            assert!(!recorders(None)[0].1.iter().any(|a| a.contains("--device")));
        }
    }
}
