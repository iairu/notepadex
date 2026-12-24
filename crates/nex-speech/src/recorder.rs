//! Keeps what a microphone hears in an audio file: Ogg Opus, which browsers,
//! phones and other note apps play, at about 11 MB an hour.
//!
//! The file is written while the recording goes on. When the program or the
//! computer stops in the middle, all but the last second is there.

use opus_pure::{Application, OggOpusWriter, OpusEncoder, OpusHead};
use std::fs::File;
use std::path::Path;

/// Bits a second: speech is clear, and hard to tell from the original.
const BITRATE: i32 = 24_000;
/// 20 ms.
const FRAME: usize = crate::SAMPLE_RATE as usize / 50;
/// Bytes a page of the file has: about half a second.
const PAGE: usize = 1500;
/// Opus counts in samples of 48 kHz.
const TICKS: i64 = 48_000 / crate::SAMPLE_RATE as i64;

pub struct Recorder {
    encoder: OpusEncoder,
    /// None once it is finished.
    writer: Option<OggOpusWriter<File>>,
    /// Samples that do not fill a frame yet.
    rest: Vec<f32>,
    samples: u64,
    pre_skip: i64,
    packet: Vec<u8>,
}

impl Recorder {
    /// Starts the file at `path`, which must not exist.
    pub fn create(path: &Path) -> Result<Recorder, String> {
        let rate = crate::SAMPLE_RATE as i32;
        let mut encoder = OpusEncoder::new(rate, 1, Application::Voip).map_err(text)?;
        encoder.bitrate_bps = BITRATE;
        let head = OpusHead::for_encoder(&encoder, crate::SAMPLE_RATE);
        let pre_skip = i64::from(head.pre_skip);
        let file = File::options()
            .write(true)
            .create_new(true)
            .open(path)
            .map_err(text)?;
        let mut writer = OggOpusWriter::new(file, head).map_err(text)?;
        writer.set_page_target(PAGE);
        Ok(Recorder {
            encoder,
            writer: Some(writer),
            rest: Vec::new(),
            samples: 0,
            pre_skip,
            packet: vec![0; 4000],
        })
    }

    /// Adds `sound`, at the rate the models hear.
    pub fn push(&mut self, sound: &[f32]) -> Result<(), String> {
        self.samples += sound.len() as u64;
        self.rest.extend_from_slice(sound);
        self.write(None)
    }

    /// Writes the frames that are full; `end`: where the sound ends.
    fn write(&mut self, end: Option<i64>) -> Result<(), String> {
        let Some(writer) = &mut self.writer else {
            return Ok(());
        };
        let full = self.rest.len() / FRAME * FRAME;
        for frame in self.rest[..full].chunks_exact(FRAME) {
            let n = self
                .encoder
                .encode(frame, FRAME, &mut self.packet)
                .map_err(text)?;
            let packet = &self.packet[..n];
            let left = end.map(|e| e - writer.granule());
            match left {
                Some(left) if left < FRAME as i64 * TICKS => writer
                    .write_packet_with_duration(packet, left.max(0) as u32)
                    .map_err(text)?,
                _ => writer.write_packet(packet).map_err(text)?,
            }
        }
        self.rest.drain(..full);
        Ok(())
    }

    /// How long it is, in seconds.
    pub fn seconds(&self) -> f32 {
        self.samples as f32 / crate::SAMPLE_RATE as f32
    }

    /// Ends the file.
    pub fn finish(mut self) -> Result<(), String> {
        // what the encoder still holds, to the end of a frame
        let end = self.pre_skip + self.samples as i64 * TICKS;
        let written = self.rest.len() + self.encoder.lookahead();
        self.rest.resize(written.next_multiple_of(FRAME), 0.0);
        self.write(Some(end))?;
        match self.writer.take() {
            Some(w) => {
                let file = w.finish().map_err(text)?;
                file.sync_all().map_err(text)
            }
            None => Ok(()),
        }
    }
}

fn text(e: impl std::fmt::Display) -> String {
    e.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(seconds: f32) -> Vec<f32> {
        (0..(seconds * crate::SAMPLE_RATE as f32) as usize)
            .map(|i| (i as f32 * 440.0 * std::f32::consts::TAU / 16000.0).sin() * 0.5)
            .collect()
    }

    fn at(name: &str) -> std::path::PathBuf {
        let path = std::env::temp_dir().join(format!("nex-recorder-{}-{name}", std::process::id()));
        let _ = std::fs::remove_file(&path);
        path
    }

    #[test]
    fn what_is_recorded_can_be_read() {
        let path = at("tone.ogg");
        let mut r = Recorder::create(&path).unwrap();
        for piece in tone(3.21).chunks(701) {
            r.push(piece).unwrap();
        }
        assert!((r.seconds() - 3.21).abs() < 0.01);
        r.finish().unwrap();
        let sound = crate::audio::read(&path, &mut || true).unwrap();
        assert!(sound.len().abs_diff(51_360) < 700, "{}", sound.len());
        let loud = |s: &[f32]| (s.iter().map(|v| v * v).sum::<f32>() / s.len() as f32).sqrt();
        let middle = loud(&sound[16_000..32_000]);
        assert!((middle - 0.354).abs() < 0.06, "{middle}");
        let s = crate::audio::Sound::open(&path, 48_000, 2).unwrap();
        assert!((s.seconds.unwrap() - 3.21).abs() < 0.03, "{:?}", s.seconds);
        // never over another file
        assert!(Recorder::create(&path).is_err());
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn a_recording_that_was_cut_short_can_be_read() {
        let path = at("cut.ogg");
        let mut r = Recorder::create(&path).unwrap();
        r.push(&tone(5.0)).unwrap();
        // the program stops here: nothing more is written
        std::mem::forget(r);
        let sound = crate::audio::read(&path, &mut || true).unwrap();
        assert!(sound.len() > 4 * 16_000, "{}", sound.len());
        let _ = std::fs::remove_file(path);
    }
}
