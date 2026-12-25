//! The logs of tabs out of sight, packed (nex_log) when crate::sleep wants
//! their memory. What their files get meanwhile waits as it was read, and
//! the filters, the selection and the place in the log are as they were
//! when the tab is shown again.

use super::*;
use nex_log::model::Packed;
use std::collections::VecDeque;
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::sync::Mutex;
use std::time::Duration;

/// How long the window waits for a log to be unpacked before it says so.
const PATIENCE: Duration = match cfg!(test) {
    true => Duration::from_secs(60),
    false => Duration::from_millis(40),
};
/// When this many bytes wait, the log is unpacked to take them in.
const MOST_WAITING: usize = 16 << 20;

/// The lines of a view that rests.
pub(super) enum Rest {
    /// To be packed on another thread, which has not begun while they are
    /// in the slot.
    Packing(Arc<Mutex<Option<Merged>>>, Receiver<Packed>),
    Packed(Box<Packed>),
    Waking(Receiver<Merged>),
}

/// What was read from a file and is not in the view yet.
#[derive(Default)]
pub(super) struct Waiting {
    events: VecDeque<tail::Event>,
    bytes: usize,
}

fn bytes_of(e: &tail::Event) -> usize {
    match e {
        tail::Event::Lines { batch, .. } => {
            batch.text.len() + batch.lines.len() * size_of::<model::BatchLine>()
        }
        _ => 0,
    }
}

impl Waiting {
    pub fn next(&mut self) -> Option<tail::Event> {
        let event = self.events.pop_front()?;
        self.bytes -= bytes_of(&event);
        Some(event)
    }

    fn push(&mut self, event: tail::Event) {
        self.bytes += bytes_of(&event);
        self.events.push_back(event);
    }
}

impl View {
    pub(super) fn rests(&self) -> bool {
        self.rest.is_some()
    }

    fn waiting(&self) -> usize {
        self.feeds.iter().map(|f| f.waiting.bytes).sum()
    }

    /// (What is still being read or filtered is wanted soon.)
    fn may_rest(&self) -> bool {
        !self.rests() && !self.feeds.iter().any(|f| f.loading) && self.merged.progress() == 1.0
    }

    fn pack(&mut self) {
        if !self.may_rest() {
            return;
        }
        let slot = Arc::new(Mutex::new(Some(std::mem::take(&mut self.merged))));
        let (send, packed) = std::sync::mpsc::channel();
        let mine = slot.clone();
        crate::workers::run(move || {
            let merged = mine.lock().unwrap_or_else(|e| e.into_inner()).take();
            if let Some(merged) = merged {
                let _ = send.send(merged.pack());
                crate::sleep::give_back();
            }
        });
        self.rest = Some(Rest::Packing(slot, packed));
    }

    /// Begins to unpack the lines, if they are packed.
    fn begin_to_wake(&mut self) {
        self.rest = match self.rest.take() {
            Some(Rest::Packing(slot, packed)) => {
                let back = slot.lock().unwrap_or_else(|e| e.into_inner()).take();
                match back {
                    Some(merged) => {
                        self.merged = merged;
                        None
                    }
                    None => Some(unpack(move || packed.recv().ok())),
                }
            }
            Some(Rest::Packed(packed)) => Some(unpack(move || Some(*packed))),
            rest => rest,
        };
    }

    /// Takes the lines that are unpacked, after waiting for up to `most`.
    /// Whether the view is awake.
    fn woken(&mut self, most: Option<Duration>) -> bool {
        self.begin_to_wake();
        let Some(Rest::Waking(from)) = &self.rest else {
            return true;
        };
        let merged = match most {
            Some(most) => from.recv_timeout(most),
            None => from.recv().map_err(|_| RecvTimeoutError::Disconnected),
        };
        match merged {
            Ok(merged) => self.merged = merged,
            Err(RecvTimeoutError::Timeout) => return false,
            Err(RecvTimeoutError::Disconnected) => self.failed(),
        }
        self.rest = None;
        true
    }

    /// The lines are lost: what the files get from now on still shows.
    fn failed(&mut self) {
        self.merged = Merged::default();
        for f in &mut self.feeds {
            self.merged.add_source();
            f.missing = Some("close the log and open it again to see all of it".into());
            if let Origin::Text { revision, .. } = &mut f.origin {
                *revision = None;
            }
        }
        self.forget_places();
        self.apply_view();
    }

    /// The lines are there when this returns.
    pub(super) fn wake(&mut self) {
        self.woken(None);
    }

    /// For the view on screen. False: the lines are still being unpacked.
    pub(super) fn wake_soon(&mut self, ctx: &egui::Context) -> bool {
        let before = matches!(self.rest, Some(Rest::Waking(_)));
        let patience = if before { Duration::ZERO } else { PATIENCE };
        let awake = self.woken(Some(patience));
        if !awake {
            ctx.request_repaint_after(Duration::from_millis(20));
        }
        awake
    }

    /// Once a frame: a view that rests keeps what its files got for later.
    /// Whether it is awake.
    pub(super) fn go_on_resting(&mut self, ctx: &egui::Context) -> bool {
        if let Some(Rest::Packing(_, from)) = &self.rest {
            if let Ok(packed) = from.try_recv() {
                self.rest = Some(Rest::Packed(Box::new(packed)));
            }
        }
        if !self.rests() {
            return true;
        }
        for f in &mut self.feeds {
            if let Origin::File(follower) = &f.origin {
                while let Ok(event) = follower.events.try_recv() {
                    f.waiting.push(event);
                }
            }
        }
        if self.waiting() < MOST_WAITING {
            return false;
        }
        let awake = self.woken(Some(Duration::ZERO));
        if !awake {
            ctx.request_repaint_after(Duration::from_millis(20));
        }
        awake
    }

    /// About how much memory its lines take, and how much of that
    /// [`pack`](Self::pack) would free.
    fn weight(&self) -> (usize, usize) {
        match &self.rest {
            None => {
                let size = self.merged.size();
                (size, if self.may_rest() { size } else { 0 })
            }
            Some(Rest::Packed(p)) => (p.size() + self.waiting(), 0),
            Some(_) => (self.waiting(), 0),
        }
    }
}

fn unpack(from: impl FnOnce() -> Option<Packed> + Send + 'static) -> Rest {
    let (send, merged) = std::sync::mpsc::channel();
    // (not in line behind other work: somebody is waiting)
    std::thread::spawn(move || {
        if let Some(packed) = from() {
            let _ = send.send(packed.unpack());
        }
    });
    Rest::Waking(merged)
}

/// About how much memory the log of tab `id` takes, and how much of that
/// [`pack`] would free.
pub fn weight(app: &App, id: u64) -> (usize, usize) {
    app.logs.views.get(&id).map_or((0, 0), View::weight)
}

/// Packs the log of tab `id`, which is not on screen.
pub fn pack(app: &mut App, id: u64) {
    if let Some(view) = app.logs.views.get_mut(&id) {
        view.pack();
    }
}
