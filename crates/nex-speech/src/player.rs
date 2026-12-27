//! Plays an audio file, from anywhere in it and faster or slower. The file
//! is read while it plays, so an hour of sound takes no more memory than a
//! minute.

use crate::audio::{Piece, Sound};
use crate::resample::Resampler;
use crate::speaker::{Speaker, Stop};
use crate::stretch::Stretch;
use crate::whisper::Error;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// How often the one who plays is woken, in seconds.
const TICK: f64 = 0.1;
/// Opus is decoded from this long before the place asked for, in seconds,
/// for its decoder to find its feet.
const RUN_UP: f64 = 0.08;

#[derive(Default)]
struct Shared {
    /// Seconds into the file, as the bits of an f64.
    position: AtomicU64,
    ended: AtomicBool,
    dropped: AtomicBool,
    error: Mutex<Option<String>>,
}

/// A file that is playing. Dropping it stops the sound.
pub struct Player {
    shared: Arc<Shared>,
    stop: Stop,
}

impl Player {
    /// Plays the file at `path` from `from` (in seconds). `wake` is called
    /// while it plays and when it ends.
    pub fn start(path: &Path, from: f64, speed: f32, wake: impl Fn() + Send + 'static) -> Player {
        let shared = Arc::new(Shared::default());
        shared.position.store(from.to_bits(), Relaxed);
        let stop = Stop::default();
        let (s, until, path) = (shared.clone(), stop.clone(), PathBuf::from(path));
        std::thread::spawn(move || {
            if let Err(e) = play(&path, from, speed, &s, &until, &wake) {
                if let Ok(mut slot) = s.error.lock() {
                    *slot = Some(e);
                }
            }
            s.ended.store(true, Relaxed);
            wake();
        });
        Player { shared, stop }
    }

    /// Plays the sound of the video at `path`, which is `seconds` long if
    /// that is known. A video may have no sound, or sound that ends before
    /// it does: the time goes on without.
    pub fn start_film(
        path: &Path,
        from: f64,
        speed: f32,
        seconds: Option<f64>,
        wake: impl Fn() + Send + 'static,
    ) -> Player {
        let shared = Arc::new(Shared::default());
        shared.position.store(from.to_bits(), Relaxed);
        let stop = Stop::default();
        let (s, until, path) = (shared.clone(), stop.clone(), PathBuf::from(path));
        std::thread::spawn(move || {
            let heard = play(&path, from, speed, &s, &until, &wake);
            match (heard, seconds) {
                (_, Some(end)) => silence(end, speed, &s, &wake),
                (Err(e), None) => {
                    if let Ok(mut slot) = s.error.lock() {
                        *slot = Some(e);
                    }
                }
                _ => {}
            }
            s.ended.store(true, Relaxed);
            wake();
        });
        Player { shared, stop }
    }

    /// Where it is, in seconds.
    pub fn position(&self) -> f64 {
        f64::from_bits(self.shared.position.load(Relaxed))
    }

    pub fn ended(&self) -> bool {
        self.shared.ended.load(Relaxed)
    }

    /// Why it ended before the end of the file.
    pub fn error(&self) -> Option<String> {
        self.shared.error.lock().ok()?.take()
    }
}

impl Drop for Player {
    fn drop(&mut self) {
        self.shared.dropped.store(true, Relaxed);
        self.stop.stop();
    }
}

/// The time goes on up to `end`, without sound.
fn silence(end: f64, speed: f32, shared: &Shared, wake: &dyn Fn()) {
    let from = f64::from_bits(shared.position.load(Relaxed));
    let since = Instant::now();
    let mut woken = 0.0;
    while !shared.dropped.load(Relaxed) {
        let gone = since.elapsed().as_secs_f64();
        let at = from + gone * f64::from(speed);
        if at >= end {
            break;
        }
        shared.position.store(at.to_bits(), Relaxed);
        if gone - woken >= TICK {
            woken = gone;
            wake();
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn why(e: Error) -> String {
    match e {
        Error::Failed(e) => e,
        Error::Cancelled => "cancelled".into(),
    }
}

/// Two channels of what a piece has, from its frame `skip` on.
fn stereo(samples: &[f32], channels: usize, skip: usize, out: &mut Vec<f32>) {
    out.clear();
    for f in samples.chunks_exact(channels).skip(skip) {
        // more than two: the front ones
        out.extend([f[0], f[if channels > 1 { 1 } else { 0 }]]);
    }
}

/// From the rate of the file to that of the loudspeaker.
struct Rates {
    from: u32,
    sides: [Resampler; 2],
    one: Vec<f32>,
    out: [Vec<f32>; 2],
}

impl Rates {
    fn new(from: u32, to: u32) -> Rates {
        Rates {
            from,
            sides: [Resampler::between(from, to), Resampler::between(from, to)],
            one: Vec::new(),
            out: Default::default(),
        }
    }

    fn push(&mut self, sound: &[f32], out: &mut Vec<f32>) {
        for side in 0..2 {
            self.one.clear();
            self.one.extend(sound.iter().skip(side).step_by(2));
            self.out[side].clear();
            self.sides[side].push(&self.one, &mut self.out[side]);
        }
        let [left, right] = &self.out;
        out.clear();
        out.extend(left.iter().zip(right).flat_map(|(l, r)| [*l, *r]));
    }
}

fn play(
    path: &Path,
    from: f64,
    speed: f32,
    shared: &Shared,
    stop: &Stop,
    wake: &dyn Fn(),
) -> Result<(), String> {
    let mut sound = Sound::open(path, 48_000, 2).map_err(why)?;
    if from > 0.0 {
        sound.seek((from - RUN_UP).max(0.0)).map_err(why)?;
    }
    let mut speaker = Speaker::open(stop)?;
    let mut stretch: Option<(u32, Stretch)> = None;
    let mut rates: Option<Rates> = None;
    let (mut samples, mut both) = (Vec::new(), Vec::new());
    let (mut paced, mut ready) = (Vec::new(), Vec::new());
    let mut woken = 0.0;
    // the place in the file, when the pieces do not say
    let mut place = from;
    let mut tell = |speaker: &Speaker| {
        let played = speaker.played();
        let at = from + played * f64::from(speed);
        shared.position.store(at.to_bits(), Relaxed);
        if played - woken >= TICK {
            woken = played;
            wake();
        }
    };
    while let Some(Piece {
        rate,
        channels,
        start,
    }) = sound.next(&mut samples).map_err(why)?
    {
        let frames = samples.len() / channels.max(1);
        let start = start.unwrap_or(place);
        place = start + frames as f64 / f64::from(rate.max(1));
        // from before the place that was asked for
        let skip = ((from - start).max(0.0) * f64::from(rate)).round() as usize;
        if skip >= frames {
            continue;
        }
        stereo(&samples, channels, skip, &mut both);
        if stretch.as_ref().is_none_or(|(r, _)| *r != rate) {
            stretch = Some((rate, Stretch::new(rate, speed)));
        }
        if rates.as_ref().is_none_or(|r| r.from != rate) {
            rates = Some(Rates::new(rate, speaker.rate));
        }
        paced.clear();
        if let Some((_, s)) = &mut stretch {
            s.push(&both, &mut paced);
        }
        if let Some(r) = &mut rates {
            r.push(&paced, &mut ready);
        }
        if ready.is_empty() {
            continue;
        }
        if !speaker.write(&ready)? {
            return Ok(());
        }
        tell(&speaker);
    }
    speaker.end();
    while !speaker.done() {
        std::thread::sleep(Duration::from_millis(20));
        tell(&speaker);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_film_without_sound_has_a_time() {
        let none = Path::new("there-is-no-such.mp4");
        let p = Player::start_film(none, 1.0, 2.0, Some(1.4), || ());
        let since = Instant::now();
        let mut seen = Vec::new();
        while !p.ended() && since.elapsed() < Duration::from_secs(20) {
            seen.push(p.position());
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(p.ended() && p.error().is_none());
        assert!(since.elapsed() >= Duration::from_millis(190));
        assert!(seen.is_sorted() && seen[0] >= 1.0);
        assert!((1.2..1.4).contains(&p.position()), "{}", p.position());

        let p = Player::start_film(none, 0.0, 1.0, None, || ());
        while !p.ended() {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(p.error().is_some());
    }
}
