//! The pictures of a video file. NotepadEX brings no decoder of its own,
//! which would add megabytes to it and patents to its licence: the one that
//! the system has does the work, in a process of its own.
//!
//! * Windows: Media Foundation, in a process without files and network that
//!   is handed the video open (nex-cell). If there is no decoder in there,
//!   in one that is not shut in.
//! * macOS: AVFoundation, in NotepadEX's own program started again
//!   ([`run_if_asked`]).
//! * Linux: the program `ffmpeg`. Also elsewhere, for what the system cannot
//!   decode, if it is installed.
//!
//! Such a process writes pictures into a pipe, which holds it back once
//! [`AHEAD`] of them wait. It runs while a video plays and not longer.
//! There is no sound here: nex-speech plays it.

mod ffmpeg;
mod look;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(any(windows, target_os = "macos"))]
mod own;
#[cfg(windows)]
mod windows;

pub use look::{look, Shape};
#[cfg(any(windows, target_os = "macos"))]
pub use own::run_if_asked;

use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::mpsc::{sync_channel, Receiver, SyncSender, TryRecvError};
use std::sync::{Arc, Mutex};

/// The pictures that wait to be shown.
const AHEAD: usize = 3;
/// The most pictures a second. More are left out.
const RATE: f64 = 30.0;

/// Nothing of this kind is done here.
#[cfg(not(any(windows, target_os = "macos")))]
pub fn run_if_asked() -> Option<i32> {
    None
}

/// One picture: four bytes a pixel (RGBA, opaque).
#[derive(Clone, PartialEq)]
pub struct Frame {
    pub size: [usize; 2],
    pub rgba: Vec<u8>,
    /// How many quarters it is still to be turned to the right.
    pub turns: u8,
    /// When it is shown, in seconds.
    pub at: f64,
}

#[derive(Default)]
struct Shared {
    stopped: AtomicBool,
    running: Mutex<Option<Running>>,
    error: Mutex<Option<String>>,
}

/// The process that decodes.
enum Running {
    Program(std::process::Child),
    #[cfg(windows)]
    Cell(nex_cell::Cell),
}

impl Running {
    fn end(&mut self) {
        match self {
            Running::Program(c) => {
                let _ = c.kill();
                let _ = c.wait();
            }
            #[cfg(windows)]
            Running::Cell(c) => c.kill(),
        }
    }
}

impl Shared {
    /// Keeps `running`, to end it. False when that is already asked for.
    fn keep(&self, mut running: Running) -> bool {
        let mut place = self.running.lock().unwrap_or_else(|e| e.into_inner());
        if self.stopped.load(Relaxed) {
            running.end();
            return false;
        }
        *place = Some(running);
        true
    }

    fn end(&self) {
        let mut place = self.running.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(mut r) = place.take() {
            r.end();
        }
    }
}

/// The pictures of a video from some place on. Dropping it ends the process
/// that decodes them.
pub struct Film {
    frames: Receiver<Frame>,
    next: Option<Frame>,
    ended: bool,
    shared: Arc<Shared>,
}

impl Film {
    /// Decodes the video at `path` from `from` (in seconds). Its pictures are
    /// made smaller to fit into `most` before they are turned, never larger. `wake` is called when
    /// the first is there, and when there will be none.
    pub fn start(
        path: &Path,
        shape: &Shape,
        from: f64,
        most: [u32; 2],
        wake: impl Fn() + Send + 'static,
    ) -> Film {
        let (send, frames) = sync_channel(AHEAD);
        let shared = Arc::new(Shared::default());
        let job = Job {
            path: path.to_path_buf(),
            from: match shape.seconds {
                // (there is a picture there)
                Some(s) => from.min(s - 0.1).max(0.0),
                None => from.max(0.0),
            },
            size: fit(shape.size, most),
            turns: shape.turns,
        };
        let s = shared.clone();
        std::thread::spawn(move || {
            if let Err(e) = job.run(&s, &send, &wake) {
                if !s.stopped.load(Relaxed) {
                    *s.error.lock().unwrap_or_else(|e| e.into_inner()) = Some(e);
                }
            }
            s.end();
            drop(send);
            wake();
        });
        Film {
            frames,
            next: None,
            ended: false,
            shared,
        }
    }

    /// The picture to show at `now` (in seconds), if it is another one than
    /// before.
    pub fn at(&mut self, now: f64) -> Option<Frame> {
        let mut due = None;
        while self.peek().is_some_and(|f| f.at <= now) {
            due = self.next.take();
        }
        due
    }

    /// The next picture, whenever it is to be shown.
    pub fn first(&mut self) -> Option<Frame> {
        self.peek();
        self.next.take()
    }

    fn peek(&mut self) -> Option<&Frame> {
        if self.next.is_none() {
            match self.frames.try_recv() {
                Ok(f) => self.next = Some(f),
                Err(TryRecvError::Empty) => {}
                Err(TryRecvError::Disconnected) => self.ended = true,
            }
        }
        self.next.as_ref()
    }

    /// When the next picture is to be shown, if it is there.
    pub fn due(&mut self) -> Option<f64> {
        self.peek().map(|f| f.at)
    }

    /// No more pictures come.
    pub fn ended(&self) -> bool {
        self.ended
    }

    /// Why there are none.
    pub fn error(&self) -> Option<String> {
        let mut e = self.shared.error.lock().unwrap_or_else(|e| e.into_inner());
        e.take()
    }
}

impl Drop for Film {
    fn drop(&mut self) {
        self.shared.stopped.store(true, Relaxed);
        self.shared.end();
    }
}

/// `size` made smaller to fit into `most`: even numbers, as decoders like
/// them.
fn fit(size: [u32; 2], most: [u32; 2]) -> [u32; 2] {
    let [w, h] = size.map(|n| f64::from(n.max(2)));
    let scale = (f64::from(most[0].max(2)) / w)
        .min(f64::from(most[1].max(2)) / h)
        .min(1.0);
    [w, h].map(|n| (((n * scale / 2.0).round() as u32) * 2).max(2))
}

struct Job {
    path: PathBuf,
    from: f64,
    size: [u32; 2],
    turns: u8,
}

impl Job {
    fn run(
        &self,
        shared: &Shared,
        send: &SyncSender<Frame>,
        wake: &dyn Fn(),
    ) -> Result<(), String> {
        #[cfg(any(windows, target_os = "macos"))]
        {
            let mut any = false;
            let done = own::read(self, shared, |f| {
                let first = !std::mem::replace(&mut any, true);
                hand(send, f, first.then_some(wake))
            });
            let Err(e) = done else { return Ok(()) };
            // (a video that broke off is not begun anew)
            if any || shared.stopped.load(Relaxed) {
                return Err(e);
            }
            shared.end();
            match self.with_ffmpeg(shared, send, wake) {
                Err(ffmpeg::Error::Missing) => Err(e),
                Err(ffmpeg::Error::Failed(e)) => Err(e),
                Ok(()) => Ok(()),
            }
        }
        #[cfg(not(any(windows, target_os = "macos")))]
        self.with_ffmpeg(shared, send, wake).map_err(|e| match e {
            ffmpeg::Error::Missing => "install ffmpeg to see its picture".into(),
            ffmpeg::Error::Failed(e) => e,
        })
    }

    fn with_ffmpeg(
        &self,
        shared: &Shared,
        send: &SyncSender<Frame>,
        wake: &dyn Fn(),
    ) -> Result<(), ffmpeg::Error> {
        let mut any = false;
        ffmpeg::read(self, shared, |f| {
            let first = !std::mem::replace(&mut any, true);
            hand(send, f, first.then_some(wake))
        })
    }
}

/// False when nobody wants it.
fn hand(send: &SyncSender<Frame>, frame: Frame, wake: Option<&dyn Fn()>) -> bool {
    let wanted = send.send(frame).is_ok();
    if let (true, Some(wake)) = (wanted, wake) {
        wake();
    }
    wanted
}

/// The next `len` bytes; none at the end.
fn piece(from: &mut impl Read, len: usize) -> Option<Vec<u8>> {
    let mut out = vec![0; len];
    from.read_exact(&mut out).ok()?;
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pictures_are_made_smaller_only() {
        assert_eq!(fit([1920, 1080], [960, 960]), [960, 540]);
        assert_eq!(fit([320, 180], [960, 960]), [320, 180]);
        assert_eq!(fit([1080, 1920], [4000, 480]), [270, 480]);
        assert_eq!(fit([0, 0], [0, 0]), [2, 2]);
    }
}
