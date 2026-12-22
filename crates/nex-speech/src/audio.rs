//! Reads the sound of an audio or video file, as the models hear it:
//! 16 kHz, one channel.

use crate::resample::Resampler;
use crate::whisper::Error;
use std::path::Path;
use symphonia::core::codecs::audio::well_known::CODEC_ID_OPUS;
use symphonia::core::codecs::audio::{AudioDecoder, AudioDecoderOptions};
use symphonia::core::codecs::CodecParameters;
use symphonia::core::errors::Error as MediaError;
use symphonia::core::formats::probe::Hint;
use symphonia::core::formats::{FormatOptions, TrackType};
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::MetadataOptions;

/// The files that can be read, for the Open dialog. Videos are read for
/// their sound.
pub const EXTENSIONS: &[&str] = &[
    "mp3", "m4a", "m4b", "aac", "mp4", "mov", "wav", "flac", "ogg", "oga", "opus", "webm", "mkv",
    "mka", "aif", "aiff", "caf", "mp2",
];

enum Decoder {
    Symphonia(Box<dyn AudioDecoder>),
    Opus(Box<opus_decoder::OpusDecoder>),
}

fn failed(e: impl std::fmt::Display) -> Error {
    Error::Failed(e.to_string())
}

/// The sound of the file at `path`. `go_on` returns false to cancel.
pub fn read(path: &Path, go_on: &mut dyn FnMut() -> bool) -> Result<Vec<f32>, Error> {
    let file = std::fs::File::open(path).map_err(failed)?;
    let mut hint = Hint::new();
    if let Some(e) = path.extension().and_then(|e| e.to_str()) {
        hint.with_extension(e);
    }
    let stream = MediaSourceStream::new(Box::new(file), Default::default());
    let mut format = symphonia::default::get_probe()
        .probe(
            &hint,
            stream,
            FormatOptions::default(),
            MetadataOptions::default(),
        )
        .map_err(|_| failed("this is not an audio file NotepadEX can read"))?;
    let track = format
        .default_track(TrackType::Audio)
        .or_else(|| format.first_track(TrackType::Audio))
        .ok_or_else(|| failed("there is no sound in the file"))?;
    let id = track.id;
    let Some(CodecParameters::Audio(params)) = &track.codec_params else {
        return Err(failed("the sound of the file is in an unknown format"));
    };
    let mut decoder = if params.codec == CODEC_ID_OPUS {
        // decoded to one channel, at the rate the models hear
        let d = opus_decoder::OpusDecoder::new(crate::SAMPLE_RATE, 1).map_err(failed)?;
        Decoder::Opus(Box::new(d))
    } else {
        let d = symphonia::default::get_codecs()
            .make_audio_decoder(params, &AudioDecoderOptions::default())
            .map_err(|_| failed("the sound of the file is in a format NotepadEX cannot read"))?;
        Decoder::Symphonia(d)
    };
    let mut out = Vec::new();
    let mut resampler: Option<(u32, Resampler)> = None;
    let mut samples: Vec<f32> = Vec::new();
    let mut mono: Vec<f32> = Vec::new();
    // broken packets are skipped; a file of nothing else is an error
    let mut broken = None;
    while go_on() {
        let packet = match format.next_packet() {
            Ok(Some(p)) => p,
            Ok(None) | Err(MediaError::ResetRequired) => {
                return match (out.is_empty(), broken) {
                    (true, Some(e)) => Err(failed(e)),
                    (true, None) => Err(failed("there is no sound in the file")),
                    _ => {
                        if let Some((_, r)) = resampler {
                            r.finish(&mut out);
                        }
                        Ok(out)
                    }
                };
            }
            // a file cut short: what there is of it
            Err(MediaError::IoError(e))
                if e.kind() == std::io::ErrorKind::UnexpectedEof && !out.is_empty() =>
            {
                return Ok(out);
            }
            Err(e) => return Err(failed(e)),
        };
        if packet.track_id != id {
            continue;
        }
        match &mut decoder {
            Decoder::Opus(d) => {
                samples.resize(d.max_frame_size_per_channel(), 0.0);
                match d.decode_float(&packet.data, &mut samples, false) {
                    Ok(n) => out.extend_from_slice(&samples[..n]),
                    Err(e) => broken = Some(e.to_string()),
                }
            }
            Decoder::Symphonia(d) => match d.decode(&packet) {
                Ok(sound) => {
                    let rate = sound.spec().rate();
                    let channels = sound.spec().channels().count().max(1);
                    sound.copy_to_vec_interleaved(&mut samples);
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
                Err(MediaError::DecodeError(e)) => broken = Some(e.to_string()),
                Err(MediaError::IoError(e)) => broken = Some(e.to_string()),
                Err(e) => return Err(failed(e)),
            },
        }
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
