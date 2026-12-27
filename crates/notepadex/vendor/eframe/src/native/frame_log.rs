//! NotepadEX: with `NOTEPADEX_FRAME_LOG=file`, a line for each frame that is
//! painted: when it began, when it was handed to the screen, both in seconds
//! since 1970, and how many letters it was the first to show.
//! `bench/latency.py` measures typing with it.

use std::io::Write as _;
use std::sync::{Mutex, OnceLock};
use std::time::Instant;

struct Log {
    file: Mutex<std::fs::File>,
    /// The same moment on both clocks.
    zero: (Instant, f64),
}

fn log() -> Option<&'static Log> {
    static LOG: OnceLock<Option<Log>> = OnceLock::new();
    LOG.get_or_init(|| {
        let path = std::env::var_os("NOTEPADEX_FRAME_LOG")?;
        let file = Mutex::new(std::fs::File::create(path).ok()?);
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
        let zero = (Instant::now(), now.ok()?.as_secs_f64());
        Some(Log { file, zero })
    })
    .as_ref()
}

/// The frame that is drawn now.
pub(super) struct Frame {
    began: Instant,
    keys: usize,
}

pub(super) fn begin(input: &egui::RawInput) -> Option<Frame> {
    log()?;
    let key = |e: &&egui::Event| matches!(e, egui::Event::Text(_));
    Some(Frame {
        began: Instant::now(),
        keys: input.events.iter().filter(key).count(),
    })
}

pub(super) fn shown(frame: Option<Frame>) {
    if let (Some(log), Some(frame)) = (log(), frame) {
        let at = |t: Instant| log.zero.1 + t.duration_since(log.zero.0).as_secs_f64();
        if let Ok(mut file) = log.file.lock() {
            let (a, b) = (at(frame.began), at(Instant::now()));
            let _ = writeln!(file, "{a:.6} {b:.6} {}", frame.keys);
        }
    }
}
