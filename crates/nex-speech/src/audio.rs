//! Reads the sound of an audio or video file: as the models hear it
//! ([`read`]: 16 kHz, one channel), or as it is, to play it ([`Sound`]).

use crate::resample::Resampler;
use crate::whisper::Error;
use std::path::Path;
use symphonia::core::codecs::audio::well_known::CODEC_ID_OPUS;
use symphonia::core::codecs::audio::{AudioDecoder, AudioDecoderOptions};
use symphonia::core::codecs::CodecParameters;
use symphonia::core::errors::Error as MediaError;
use symphonia::core::formats::probe::Hint;
use symphonia::core::formats::{FormatOptions, FormatReader, SeekMode, SeekTo, TrackType};
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::MetadataOptions;
use symphonia::core::units::{Time, TimeBase, Timestamp};

/// The files that can be read, for the Open dialog. Videos are read for
/// their sound.
pub const EXTENSIONS: &[&str] = &[
    "mp3", "m4a", "m4b", "aac", "mp4", "mov", "wav", "flac", "ogg", "oga", "opus", "webm", "mkv",
    "mka", "aif", "aiff", "caf", "mp2",
];

enum Decoder {
    Symphonia(Box<dyn AudioDecoder>),
    Opus(Box<opus_pure::OpusDecoder>),
}

fn failed(e: impl std::fmt::Display) -> Error {
    Error::Failed(e.to_string())
}

/// A piece of the sound of a file: its samples are in the buffer that was
/// given, one after another for each channel.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Piece {
    pub rate: u32,
    pub channels: usize,
    /// When it starts, in seconds, if the file says.
    pub start: Option<f64>,
}

/// An audio or video file that is read from start to end, or from anywhere
/// in it.
pub struct Sound {
    format: Box<dyn FormatReader>,
    decoder: Decoder,
    track: u32,
    time_base: Option<TimeBase>,
    /// The time of its first sample, in ticks.
    first: i64,
    /// How long it is, in seconds, if the file says.
    pub seconds: Option<f64>,
    /// The rate and channels Opus is decoded to.
    opus: (u32, usize),
    /// Broken packets are skipped; a file of nothing else is an error.
    broken: Option<String>,
    any: bool,
}

impl Sound {
    /// Opens the file at `path`. Opus has no rate of its own: it is decoded
    /// to `rate` and `channels`, and other sound is given as it is.
    pub fn open(path: &Path, rate: u32, channels: usize) -> Result<Sound, Error> {
        let file = std::fs::File::open(path).map_err(failed)?;
        let mut hint = Hint::new();
        if let Some(e) = path.extension().and_then(|e| e.to_str()) {
            hint.with_extension(e);
        }
        let stream = MediaSourceStream::new(Box::new(file), Default::default());
        let format = symphonia::default::get_probe()
            .probe(
                &hint,
                stream,
                FormatOptions::default(),
                MetadataOptions::default(),
            )
            .map_err(|_| failed("this is not a sound or video file NotepadEX can read"))?;
        let track = format
            .default_track(TrackType::Audio)
            .or_else(|| format.first_track(TrackType::Audio))
            .ok_or_else(|| failed("there is no sound in the file"))?;
        let Some(CodecParameters::Audio(params)) = &track.codec_params else {
            return Err(failed("the sound of the file is in an unknown format"));
        };
        let decoder = if params.codec == CODEC_ID_OPUS {
            let d = opus_pure::OpusDecoder::new(rate as i32, channels).map_err(failed)?;
            Decoder::Opus(Box::new(d))
        } else {
            let d = symphonia::default::get_codecs()
                .make_audio_decoder(params, &AudioDecoderOptions::default())
                .map_err(|_| {
                    failed("the sound of the file is in a format NotepadEX cannot read")
                })?;
            Decoder::Symphonia(d)
        };
        let seconds = match (track.time_base, track.duration) {
            (Some(b), Some(d)) => b.calc_duration(d).map(|t| t.as_secs_f64()),
            _ => None,
        };
        let seconds = seconds.or_else(|| {
            let rate = params.sample_rate.filter(|r| *r > 0)?;
            Some(track.num_frames? as f64 / f64::from(rate))
        });
        Ok(Sound {
            track: track.id,
            time_base: track.time_base,
            first: track.start_ts.get(),
            seconds: seconds.filter(|s| *s > 0.0),
            decoder,
            opus: (rate, channels),
            broken: None,
            any: false,
            format,
        })
    }

    /// The next piece, into `samples`; nothing at the end of the file.
    pub fn next(&mut self, samples: &mut Vec<f32>) -> Result<Option<Piece>, Error> {
        loop {
            let packet = match self.format.next_packet() {
                Ok(Some(p)) => p,
                Ok(None) | Err(MediaError::ResetRequired) => {
                    return match (self.any, self.broken.take()) {
                        (true, _) => Ok(None),
                        (false, Some(e)) => Err(failed(e)),
                        (false, None) => Err(failed("there is no sound in the file")),
                    };
                }
                // a file cut short: what there is of it
                Err(MediaError::IoError(e))
                    if e.kind() == std::io::ErrorKind::UnexpectedEof && self.any =>
                {
                    return Ok(None);
                }
                Err(e) => return Err(failed(e)),
            };
            if packet.track_id != self.track {
                continue;
            }
            let ticks = packet.pts.get().saturating_sub(self.first);
            let start = self
                .time_base
                .and_then(|b| b.calc_time(Timestamp::new(ticks)))
                .map(|t| t.as_secs_f64());
            match &mut self.decoder {
                Decoder::Opus(d) => {
                    let (rate, channels) = self.opus;
                    samples.resize(opus_pure::MAX_PACKET_SAMPLES * channels, 0.0);
                    match d.decode(&packet.data, opus_pure::MAX_PACKET_SAMPLES, samples) {
                        Ok(n) => {
                            samples.truncate(n * channels);
                            self.any = true;
                            return Ok(Some(Piece {
                                rate,
                                channels,
                                start,
                            }));
                        }
                        Err(e) => self.broken = Some(e.to_string()),
                    }
                }
                Decoder::Symphonia(d) => match d.decode(&packet) {
                    Ok(sound) => {
                        let rate = sound.spec().rate();
                        let channels = sound.spec().channels().count().max(1);
                        sound.copy_to_vec_interleaved(samples);
                        self.any = true;
                        return Ok(Some(Piece {
                            rate,
                            channels,
                            start,
                        }));
                    }
                    Err(MediaError::DecodeError(e)) => self.broken = Some(e.to_string()),
                    Err(MediaError::IoError(e)) => self.broken = Some(e.to_string()),
                    Err(e) => return Err(failed(e)),
                },
            }
        }
    }

    /// Goes on at `seconds`, or a little before: the pieces say where they
    /// start.
    pub fn seek(&mut self, seconds: f64) -> Result<(), Error> {
        let time =
            Time::try_from_secs_f64(seconds.max(0.0)).ok_or_else(|| failed("no such time"))?;
        let to = match self.time_base.and_then(|b| b.calc_timestamp(time)) {
            Some(ts) => SeekTo::Timestamp {
                ts: Timestamp::new(ts.get().saturating_add(self.first)),
                track_id: self.track,
            },
            None => SeekTo::Time {
                time,
                track_id: Some(self.track),
            },
        };
        self.format.seek(SeekMode::Accurate, to).map_err(failed)?;
        // past the end there is nothing more, which is no error
        self.any = true;
        match &mut self.decoder {
            Decoder::Opus(d) => d.reset_state().map_err(failed)?,
            Decoder::Symphonia(d) => d.reset(),
        }
        Ok(())
    }
}

/// The sound of the file at `path`. `go_on` returns false to cancel.
pub fn read(path: &Path, go_on: &mut dyn FnMut() -> bool) -> Result<Vec<f32>, Error> {
    // Opus: to one channel, at the rate the models hear
    let mut sound = Sound::open(path, crate::SAMPLE_RATE, 1)?;
    let mut out = Vec::new();
    let mut resampler: Option<(u32, Resampler)> = None;
    let mut samples: Vec<f32> = Vec::new();
    let mut mono: Vec<f32> = Vec::new();
    while go_on() {
        let Some(Piece { rate, channels, .. }) = sound.next(&mut samples)? else {
            if let Some((_, r)) = resampler {
                r.finish(&mut out);
            }
            return Ok(out);
        };
        mono.clear();
        mono.extend(
            samples
                .chunks_exact(channels)
                .map(|c| c.iter().sum::<f32>() / channels as f32),
        );
        if resampler.as_ref().is_none_or(|(r, _)| *r != rate) {
            if let Some((_, old)) = resampler.take() {
                old.finish(&mut out);
            }
        }
        let (_, r) = resampler.get_or_insert_with(|| (rate, Resampler::new(rate)));
        r.push(&mono, &mut out);
    }
    Err(Error::Cancelled)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A WAV file of `samples` at `rate`, the same in both channels.
    fn wav(rate: u32, samples: &[i16]) -> Vec<u8> {
        let data = samples.len() as u32 * 4;
        let mut b = Vec::new();
        b.extend(b"RIFF");
        b.extend((36 + data).to_le_bytes());
        b.extend(b"WAVEfmt ");
        b.extend(16u32.to_le_bytes());
        b.extend(1u16.to_le_bytes());
        b.extend(2u16.to_le_bytes());
        b.extend(rate.to_le_bytes());
        b.extend((rate * 4).to_le_bytes());
        b.extend(4u16.to_le_bytes());
        b.extend(16u16.to_le_bytes());
        b.extend(b"data");
        b.extend(data.to_le_bytes());
        for s in samples {
            b.extend(s.to_le_bytes());
            b.extend(s.to_le_bytes());
        }
        b
    }

    fn at(name: &str, bytes: &[u8]) -> std::path::PathBuf {
        let path = std::env::temp_dir().join(format!("nex-speech-{}-{name}", std::process::id()));
        std::fs::write(&path, bytes).unwrap();
        path
    }

    #[test]
    fn reads_a_wav() {
        let tone: Vec<i16> = (0..44100)
            .map(|i| ((i as f32 * 440.0 * std::f32::consts::TAU / 44100.0).sin() * 16384.0) as i16)
            .collect();
        let path = at("tone.wav", &wav(44100, &tone));
        let sound = read(&path, &mut || true).unwrap();
        assert!(sound.len().abs_diff(16000) < 50, "{}", sound.len());
        let top = sound.iter().copied().fold(0.0, f32::max);
        assert!((top - 0.5).abs() < 0.02, "{top}");
        assert_eq!(read(&path, &mut || false), Err(Error::Cancelled));
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn other_files_are_refused() {
        let path = at("text.mp3", b"This is only text, whatever its name says.");
        assert!(matches!(read(&path, &mut || true), Err(Error::Failed(_))));
        let _ = std::fs::remove_file(path);
        assert!(read(Path::new("/no/such/file.wav"), &mut || true).is_err());
    }
}
