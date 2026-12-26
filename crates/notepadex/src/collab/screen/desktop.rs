//! Pictures of the screen in the desktop app.

use super::Sender;
use nex_collab::Cue;
#[cfg(not(test))]
use nex_screen::capture::{screens, Capture, Screen};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError};
use std::time::{Duration, Instant};

#[cfg(test)]
use fake::{screens, Capture, Screen};

/// So long it waits for something to do while nobody looks.
const IDLE: Duration = Duration::from_secs(1);

/// The screens to choose from, once they are found.
pub struct Found {
    looking: Receiver<Result<Vec<Screen>, String>>,
    found: Option<Result<Vec<Screen>, String>>,
}

pub fn find(ctx: &egui::Context) -> Found {
    let (send, looking) = channel();
    let ctx = ctx.clone();
    std::thread::spawn(move || {
        let _ = send.send(screens());
        ctx.request_repaint();
    });
    Found {
        looking,
        found: None,
    }
}

impl Found {
    pub fn look(&mut self) -> Option<Result<Vec<Screen>, String>> {
        if let Ok(found) = self.looking.try_recv() {
            self.found = Some(found);
        }
        self.found.clone()
    }
}

/// Takes the pictures on a thread, which ends when the cues do.
pub struct Source;

impl Source {
    pub fn start(sender: Sender, screen: String) -> Result<Source, String> {
        let (tell, cues) = channel();
        sender.line.cues(Some(Box::new(move |cue| {
            let _ = tell.send(cue);
        })));
        std::thread::Builder::new()
            .name("screen".into())
            .spawn(move || {
                let mut sender = sender;
                if let Err(why) = run(&mut sender, &screen, &cues) {
                    sender.fail(why);
                }
            })
            .map(|_| Source)
            .map_err(|e| e.to_string())
    }
}

fn run(s: &mut Sender, screen: &str, cues: &Receiver<Cue>) -> Result<(), String> {
    while !s.may_look() {
        if s.is_over() {
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    let mut capture = Capture::open(screen)?;
    let mut next = Instant::now();
    while !s.is_over() {
        let left = next.saturating_duration_since(Instant::now());
        let mut cue = cues.recv_timeout(if s.needs_picture() || s.wanted {
            left
        } else {
            IDLE
        });
        loop {
            match cue {
                Ok(c) => s.cue(c),
                Err(RecvTimeoutError::Timeout) => break,
                Err(RecvTimeoutError::Disconnected) => return Ok(()),
            }
            cue = cues.recv_timeout(Duration::ZERO);
        }
        if Instant::now() >= next {
            let start = Instant::now();
            if s.needs_picture() {
                if let Some(f) = capture.look()? {
                    s.picture(f);
                }
            }
            next = start + s.pause(start.elapsed());
        }
        s.push(Duration::MAX);
    }
    Ok(())
}

/// A screen for the interface tests: red, with a square that moves.
#[cfg(test)]
mod fake {
    use nex_screen::Frame;

    #[derive(Clone)]
    pub struct Screen {
        pub id: String,
        pub name: String,
    }

    pub fn screens() -> Result<Vec<Screen>, String> {
        let name = |n| Screen {
            id: format!("{n}"),
            name: format!("Screen {n}"),
        };
        Ok(vec![name(1), name(2)])
    }

    pub struct Capture(usize);

    impl Capture {
        pub fn open(_: &str) -> Result<Capture, String> {
            Ok(Capture(0))
        }

        pub fn look(&mut self) -> Result<Option<Frame>, String> {
            let (width, height) = (640, 400);
            self.0 = (self.0 + 16) % (width - 64);
            let mut pixels = [200, 30, 30, 255].repeat(width * height);
            for y in 100..164 {
                let at = (y * width + self.0) * 4;
                pixels[at..at + 64 * 4].copy_from_slice(&[255; 64 * 4]);
            }
            Ok(Some(Frame {
                width,
                height,
                pixels,
            }))
        }
    }
}
