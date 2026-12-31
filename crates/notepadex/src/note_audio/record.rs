//! The thread that records: what the microphone hears goes into the file.

use nex_speech::microphone::Microphone;
use nex_speech::recorder::Recorder;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering::Relaxed};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Arc;
use std::time::Duration;

const TICK: Duration = Duration::from_millis(40);
/// Nothing but zeros this long: the microphone is off, or not allowed.
const DEAD: usize = 4 * nex_speech::SAMPLE_RATE as usize;

#[derive(Debug, PartialEq)]
pub enum News {
    /// The microphone is open, and the file is there.
    Started,
    /// Said while it goes on.
    Warning(&'static str),
    Done,
    /// It ended by itself. What was recorded until then is in the file.
    Failed(String),
}

#[derive(Default)]
pub struct Shared {
    stop: AtomicBool,
    pub paused: AtomicBool,
    /// How loud it is (0 to 1), as the bits of an f32.
    level: AtomicU32,
    /// Hundredths of seconds that are in the file.
    length: AtomicU64,
}

impl Shared {
    pub fn level(&self) -> f32 {
        f32::from_bits(self.level.load(Relaxed))
    }

    pub fn seconds(&self) -> f32 {
        self.length.load(Relaxed) as f32 / 100.0
    }
}

/// A recording that is going on. Dropping it ends it, and waits for its
/// file.
pub struct Session {
    pub shared: Arc<Shared>,
    pub news: Receiver<News>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Session {
    pub fn stop(&self) {
        self.shared.stop.store(true, Relaxed);
    }

    pub fn stopping(&self) -> bool {
        self.shared.stop.load(Relaxed)
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.stop();
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

pub fn start(ctx: &egui::Context, microphone: &str, path: PathBuf) -> Session {
    let shared = Arc::new(Shared::default());
    let (tell, news) = channel();
    let (ctx, s) = (ctx.clone(), shared.clone());
    let microphone = Some(microphone.to_string()).filter(|m| !m.is_empty());
    let thread = std::thread::spawn(move || {
        let end = match record(&ctx, microphone.as_deref(), path, &s, &tell) {
            Ok(()) => News::Done,
            Err(e) => News::Failed(e),
        };
        let _ = tell.send(end);
        ctx.request_repaint();
    });
    Session {
        shared,
        news,
        thread: Some(thread),
    }
}

/// How loud `sound` is, from a whisper (0) to a shout (1).
fn loudness(sound: &[f32]) -> f32 {
    let power = sound.iter().map(|s| s * s).sum::<f32>() / sound.len().max(1) as f32;
    ((10.0 * power.max(1e-9).log10() + 55.0) / 45.0).clamp(0.0, 1.0)
}

fn record(
    ctx: &egui::Context,
    microphone: Option<&str>,
    path: PathBuf,
    shared: &Shared,
    tell: &Sender<News>,
) -> Result<(), String> {
    let microphone = Microphone::open(microphone)?;
    let mut file: Option<Recorder> = None;
    let mut dead = Some(0);
    let run = (|| {
        while !shared.stop.load(Relaxed) {
            std::thread::sleep(TICK);
            let sound = microphone.read()?;
            if sound.is_empty() {
                continue;
            }
            // (made with the first sound: without a microphone there is no
            // file)
            let file = match &mut file {
                Some(f) => f,
                None => {
                    let new =
                        Recorder::create(&path).map_err(|e| format!("{}: {e}", path.display()))?;
                    let _ = tell.send(News::Started);
                    file.insert(new)
                }
            };
            dead = dead.filter(|_| sound.iter().all(|s| *s == 0.0));
            if let Some(n) = &mut dead {
                *n += sound.len();
                if *n > DEAD {
                    dead = None;
                    let _ = tell.send(News::Warning(
                        "The microphone is silent: is it switched off, or is NotepadEX \
                         not allowed to use it in the system's privacy settings?",
                    ));
                }
            }
            let paused = shared.paused.load(Relaxed);
            let level = if paused { 0.0 } else { loudness(&sound) };
            shared.level.store(level.to_bits(), Relaxed);
            if !paused {
                file.push(&sound)?;
                let length = (file.seconds() * 100.0) as u64;
                shared.length.store(length, Relaxed);
            }
            ctx.request_repaint();
        }
        Ok::<(), String>(())
    })();
    // what there is stays, however it ended
    let kept = match file {
        Some(f) => f.finish(),
        None => run
            .clone()
            .and(Err(crate::native_lang::ui("nothing was heard").into_owned())),
    };
    run.and(kept)
}

#[cfg(test)]
mod tests {
    #[test]
    fn loud_and_quiet() {
        assert_eq!(super::loudness(&[0.0; 100]), 0.0);
        let speech = super::loudness(&[0.05; 100]);
        assert!(speech > 0.4 && speech < 0.8, "{speech}");
        assert_eq!(super::loudness(&[1.0; 100]), 1.0);
    }
}
