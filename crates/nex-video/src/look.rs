//! What a video file says about itself. Nothing is decoded: only the tables
//! at its beginning or end are read, in Rust.

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;
use symphonia::core::codecs::CodecParameters;
use symphonia::core::formats::probe::Hint;
use symphonia::core::formats::{FormatOptions, TrackType};
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::MetadataOptions;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Shape {
    /// Its width and height, before it is turned.
    pub size: [u32; 2],
    /// How many quarters it is turned to the right to be shown: phones film
    /// upright that way.
    pub turns: u8,
    /// How long it is, if the file says.
    pub seconds: Option<f64>,
}

impl Shape {
    /// Its width and height as it is shown.
    pub fn shown(&self) -> [u32; 2] {
        let [w, h] = self.size;
        if self.turns % 2 == 1 {
            [h, w]
        } else {
            [w, h]
        }
    }
}

/// The video in the file at `path`; nothing if it has only sound.
pub fn look(path: &Path) -> Result<Option<Shape>, String> {
    let file = File::open(path).map_err(|e| e.to_string())?;
    let turns = file.try_clone().ok().and_then(turns).unwrap_or(0);
    let mut file = file;
    file.rewind().map_err(|e| e.to_string())?;
    let mut hint = Hint::new();
    if let Some(e) = path.extension().and_then(|e| e.to_str()) {
        hint.with_extension(e);
    }
    let format = symphonia::default::get_probe()
        .probe(
            &hint,
            MediaSourceStream::new(Box::new(file), Default::default()),
            FormatOptions::default(),
            MetadataOptions::default(),
        )
        .map_err(|_| "this is not a video NotepadEX can read".to_string())?;
    let Some(track) = format.first_track(TrackType::Video) else {
        return Ok(None);
    };
    let Some(CodecParameters::Video(v)) = &track.codec_params else {
        return Ok(None);
    };
    let (Some(w), Some(h)) = (v.width, v.height) else {
        return Ok(None);
    };
    if w == 0 || h == 0 {
        return Ok(None);
    }
    // (WebM tells the length of the whole, MP4 that of each track)
    let whole = format.media_info();
    let seconds = [
        (track.time_base, track.duration),
        (whole.time_base, whole.duration),
    ]
    .into_iter()
    .find_map(|(base, long)| Some(base?.calc_duration(long?)?.as_secs_f64()));
    Ok(Some(Shape {
        size: [w.into(), h.into()],
        turns,
        seconds: seconds.filter(|s| s.is_finite() && *s > 0.0),
    }))
}

/// A box of an MP4 file: its name, and where its content begins and ends.
fn next_box(file: &mut File, at: u64, end: u64) -> Option<([u8; 4], u64, u64)> {
    if at.checked_add(8)? > end {
        return None;
    }
    file.seek(SeekFrom::Start(at)).ok()?;
    let mut head = [0; 8];
    file.read_exact(&mut head).ok()?;
    let name = head[4..].try_into().ok()?;
    let (start, size) = match u32::from_be_bytes(head[..4].try_into().ok()?) {
        0 => (at + 8, end - at),
        1 => {
            let mut long = [0; 8];
            file.read_exact(&mut long).ok()?;
            (at + 16, u64::from_be_bytes(long))
        }
        n => (at + 8, n.into()),
    };
    let stop = at.checked_add(size)?;
    (stop >= start && stop <= end).then_some((name, start, stop))
}

/// The first box `name` between `at` and `end`.
fn find(file: &mut File, name: &[u8; 4], mut at: u64, end: u64) -> Option<(u64, u64)> {
    // (a damaged file may have no end of them)
    for _ in 0..10_000 {
        let (is, start, stop) = next_box(file, at, end)?;
        if is == *name {
            return Some((start, stop));
        }
        at = stop;
    }
    None
}

/// How an MP4 file wants its video turned ([`Shape::turns`]): the matrix in
/// the header of the track, which symphonia does not tell.
fn turns(mut file: File) -> Option<u8> {
    let end = file.metadata().ok()?.len();
    let mut first = [0; 8];
    file.rewind().ok()?;
    file.read_exact(&mut first).ok()?;
    if &first[4..] != b"ftyp" {
        return None;
    }
    let (mut at, end) = find(&mut file, b"moov", 0, end)?;
    for _ in 0..64 {
        let (start, stop) = find(&mut file, b"trak", at, end)?;
        at = stop;
        let Some((from, to)) = find(&mut file, b"tkhd", start, stop) else {
            continue;
        };
        let mut head = vec![0; (to - from).min(104) as usize];
        file.seek(SeekFrom::Start(from)).ok()?;
        file.read_exact(&mut head).ok()?;
        // version 1 has longer times
        let matrix = if head.first() == Some(&1) { 52 } else { 40 };
        let number = |i: usize| {
            let b = head.get(matrix + i * 4..matrix + i * 4 + 4)?;
            Some(i32::from_be_bytes(b.try_into().ok()?))
        };
        // sound has no size
        if number(9)? == 0 || number(10)? == 0 {
            continue;
        }
        return Some(match (number(0)?, number(1)?) {
            (0, b) if b > 0 => 1,
            (0, b) if b < 0 => 3,
            (a, 0) if a < 0 => 2,
            _ => 0,
        });
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(name: &str) -> std::path::PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("testdata")
            .join(name)
    }

    #[test]
    fn size_length_and_turn() {
        for name in ["film.mp4", "film.webm"] {
            let s = look(&file(name)).unwrap().unwrap();
            assert_eq!((s.size, s.turns), ([320, 180], 0), "{name}");
            let seconds = s.seconds.unwrap();
            assert!((1.9..2.1).contains(&seconds), "{name}: {seconds}");
        }
        let s = look(&file("turned.mp4")).unwrap().unwrap();
        assert_eq!((s.size, s.turns, s.shown()), ([320, 180], 3, [180, 320]));
    }

    #[test]
    fn damaged_files() {
        let whole = std::fs::read(file("turned.mp4")).unwrap();
        let path = std::env::temp_dir().join(format!("nex-video-{}.mp4", std::process::id()));
        for n in 0..400usize {
            let mut b = whole.clone();
            b.truncate(whole.len() - (n * 37) % whole.len());
            let k = (n * 7919) % b.len();
            b[k] ^= 1 << (n % 8);
            b[k / 9] = 0xff;
            std::fs::write(&path, &b).unwrap();
            let _ = look(&path);
        }
        std::fs::remove_file(&path).unwrap();
        assert!(look(&path).is_err());
    }
}
