//! The undo history past what the zedex buffer holds, and its limit.
//!
//! The buffer keeps each character typed as a piece of its own for good,
//! with the operation that made it: about 800 bytes for a key press. So
//! once its edits weigh enough, [`Document::settle`] starts a new buffer
//! over the same text and keeps the undo steps of the old one as [`Step`]s:
//! where text was and what stood there. The oldest of those are forgotten
//! when they take more than [`undo_limit`].
//!
//! Undo takes the steps of the buffer first and then the settled ones.
//! The buffer of before stays until the next time, so that who follows the
//! text ([`Document::change_since`]) need not start over.
//!
//! [`stored`] takes the steps to the disk and back.

use super::*;
use crate::seal::Key;
use std::collections::VecDeque;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, Weak};
use text::BufferSnapshot;

mod stored;
pub use stored::{HistoryPart, HistoryPlace, PartKey, StoredHistory};

/// What [`undo_limit`] is until it is set.
pub const DEFAULT_UNDO_LIMIT: usize = 64 * 1024 * 1024;

static LIMIT: AtomicUsize = AtomicUsize::new(DEFAULT_UNDO_LIMIT);

/// The bytes the undo history of one document may take; 0 for no limit.
pub fn undo_limit() -> usize {
    LIMIT.load(Ordering::Relaxed)
}

/// Sets the [`undo_limit`] of every document. One that is over it forgets
/// its oldest steps as it is edited on.
pub fn set_undo_limit(bytes: usize) {
    LIMIT.store(bytes, Ordering::Relaxed);
}

/// What one edit costs in the buffer besides its text, about.
const EDIT_WEIGHT: usize = 800;
/// The buffer is settled when its edits weigh this much, or less with a
/// small limit.
const SETTLE_AT: usize = 1024 * 1024;
const SETTLE_AT_LEAST: usize = 256 * 1024;
/// It waits for this much more for each mark, bookmark and change in the
/// text.
const ANCHOR_WEIGHT: usize = 64;

/// At byte `start`, `old` bytes make way for `new` bytes. Documents in
/// memory are far smaller than 4 GB: see [`crate::huge`].
#[derive(Debug, Clone, Copy, PartialEq)]
struct Splice {
    start: u32,
    old: u32,
    new: u32,
}

/// One settled undo (or redo) step: what to do to the text to take it back
/// (or do it again).
#[derive(Debug, Clone)]
struct Step {
    id: TransactionId,
    /// Steps next to each other with the same number are stored together.
    batch: u32,
    sel: Option<StepSel>,
    /// In the order of the text, by its places before the step.
    splices: Box<[Splice]>,
    /// The new text of the splices, one after the other.
    text: Box<str>,
}

impl Step {
    fn new(
        id: TransactionId,
        sel: Option<StepSel>,
        edits: impl Iterator<Item = text::Edit<usize>>,
        after: &Rope,
    ) -> Step {
        let mut text = String::new();
        let splices = edits
            .map(|e| {
                text.extend(after.chunks_in_range(e.new.clone()));
                Splice {
                    start: e.old.start as u32,
                    old: e.old.len() as u32,
                    new: e.new.len() as u32,
                }
            })
            .collect();
        Step {
            id,
            batch: 0,
            sel,
            splices,
            text: text.into(),
        }
    }

    /// How long its text is, also while that is encrypted.
    fn text_len(&self) -> usize {
        self.splices.iter().map(|s| s.new as usize).sum()
    }

    /// The bytes it takes, with a little for the allocations.
    fn cost(&self) -> usize {
        std::mem::size_of::<Step>()
            + 48
            + std::mem::size_of_val(&*self.splices)
            + self.text_len()
            + self
                .sel
                .as_ref()
                .map_or(0, |s| std::mem::size_of_val(&*s.before_extra))
    }
}

/// The undo steps of a buffer, made on another thread: thousands of edits
/// (typing at a hundred carets) take longer to take back than a frame.
struct Coming {
    /// The newest of them.
    top: TransactionId,
    #[cfg(not(target_arch = "wasm32"))]
    steps: std::thread::JoinHandle<Vec<Step>>,
}

/// Takes back every step of `buffer`, which tells what each did to the text.
/// The newest first.
fn take_back(buffer: &mut text::Buffer, sels: &mut HashMap<TransactionId, StepSel>) -> Vec<Step> {
    let edits = buffer.subscribe();
    let mut undone = Vec::new();
    while let Some((id, _)) = buffer.undo() {
        let patch = edits.consume().into_inner().into_iter();
        let sel = sels.remove(&id);
        undone.push(Step::new(id, sel, patch, buffer.as_rope()));
    }
    undone
}

/// See the module.
#[derive(Default)]
pub(super) struct Settled {
    /// The newest last; the next one to redo last. More may be
    /// [`coming`](Self::coming).
    undo: VecDeque<Arc<Step>>,
    /// The steps after those of `undo`.
    coming: Option<Coming>,
    redo: VecDeque<Arc<Step>>,
    /// The number of the batch that new steps go to, and the bytes in it.
    batch: (u32, usize),
    /// Steps came from the disk: they are looked at before they are used.
    restored: bool,
    /// What both cost together.
    bytes: usize,
    /// The newest step forgotten: the state of the text below `undo`.
    bottom: Option<TransactionId>,
    /// What the edits in the buffer weigh.
    weight: usize,
    /// Counts the buffers this document had.
    pub(super) epoch: u32,
    /// The buffer of the epoch before, as it was at its end.
    pub(super) before: Option<BufferSnapshot>,
    /// The revision of the text the buffer began with, unless text was put
    /// after it then ([`note_append`](Self::note_append)).
    pub(super) began: Option<u64>,
    /// The texts of the steps, one after the other, encrypted while the
    /// document is sealed: the steps have none then.
    sealed: Option<Vec<u8>>,
    /// Others edited the text in this epoch.
    remote: bool,
    /// The [`LineMark`]s given out, which move to a new buffer too.
    marks: Mutex<Vec<Weak<Mutex<Anchor>>>>,
    /// Instead of [`undo_limit`] and [`SETTLE_AT`], in tests.
    #[cfg(test)]
    pub(super) test_limits: Option<(usize, usize)>,
}

impl Settled {
    pub(super) fn can_undo(&self) -> bool {
        !self.undo.is_empty() || self.coming.is_some()
    }

    /// Waits for the steps made on another thread, if there are some. Whoever
    /// reads `undo` calls this first.
    fn receive(&mut self) {
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(c) = self.coming.take() {
            match c.steps.join() {
                Ok(steps) => {
                    self.bytes += steps.iter().map(Step::cost).sum::<usize>();
                    for step in steps.into_iter().rev() {
                        let step = self.batched(step);
                        self.undo.push_back(step);
                    }
                    self.trim();
                }
                // without them those before are of another text
                Err(_) => {
                    self.forget_all();
                    self.bottom = Some(c.top);
                }
            }
        }
    }

    /// The texts of all steps, encrypted. None when that did not work.
    pub(super) fn sealed(&mut self, key: &Key) -> Option<Vec<u8>> {
        self.receive();
        let all = || self.undo.iter().chain(&self.redo);
        let mut texts = Wiped(Vec::with_capacity(all().map(|s| s.text.len()).sum()));
        all().for_each(|s| texts.0.extend_from_slice(s.text.as_bytes()));
        crate::asleep::seal_checked(key, &texts)
    }

    /// Takes the texts out of the steps; `sealed` has them.
    pub(super) fn hide(&mut self, sealed: Vec<u8>) {
        for step in self.undo.iter_mut().chain(&mut self.redo) {
            // (a session that is being stored may have it for a moment)
            let mut text = std::mem::take(&mut Arc::make_mut(step).text).into_string();
            crate::secret::wipe_text(&mut text);
        }
        self.sealed = Some(sealed);
    }

    /// The texts of the steps, decrypted.
    pub(super) fn opened(&self, key: &Key) -> Option<Wiped> {
        let Some(sealed) = &self.sealed else {
            return Some(Wiped::default());
        };
        let texts = Wiped(crate::seal::open(key, sealed)?);
        let all = self.undo.iter().chain(&self.redo);
        let len: usize = all.map(|s| s.text_len()).sum();
        (len == texts.len() && std::str::from_utf8(&texts).is_ok()).then_some(texts)
    }

    /// Puts them back.
    pub(super) fn show(&mut self, texts: Wiped) {
        if self.sealed.take().is_none() {
            return;
        }
        let mut rest = texts.as_str();
        for step in self.undo.iter_mut().chain(&mut self.redo) {
            let (text, others) = rest.split_at(step.text_len());
            Arc::make_mut(step).text = text.into();
            rest = others;
        }
    }

    #[cfg(test)]
    pub(super) fn step_texts(&self) -> String {
        let all = self.undo.iter().chain(&self.redo);
        all.map(|s| &*s.text).collect()
    }

    pub(super) fn is_sealed(&self) -> bool {
        self.sealed.is_some()
    }

    pub(super) fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    /// The step that led to the text the buffer began with.
    pub(super) fn top(&self) -> Option<TransactionId> {
        let coming = self.coming.as_ref().map(|c| c.top);
        coming.or(self.undo.back().map(|s| s.id)).or(self.bottom)
    }

    /// An edit went into the buffer.
    pub(super) fn weigh(&mut self, removed: usize, inserted: usize) {
        // the inserted text is in the rope and in the operation
        self.weight += EDIT_WEIGHT + removed + 2 * inserted;
    }

    pub(super) fn forget_redo(&mut self) {
        for s in self.redo.drain(..) {
            self.bytes -= s.cost();
        }
    }

    /// The number of its batch for a new step, which are given in the order
    /// the steps were made in.
    fn batched(&mut self, mut step: Step) -> Arc<Step> {
        let (batch, bytes) = &mut self.batch;
        if *bytes >= stored::BATCH {
            (*batch, *bytes) = (*batch + 1, 0);
        }
        *bytes += step.cost();
        step.batch = *batch;
        Arc::new(step)
    }

    /// Forgets every step; the text stays the state it is.
    pub(super) fn forget_all(&mut self) {
        self.bottom = self.top();
        self.coming = None;
        self.undo = VecDeque::new();
        self.redo = VecDeque::new();
        self.bytes = 0;
    }

    /// Edits of others are not in the settled steps, whose places are
    /// wrong from here on.
    pub(super) fn note_remote(&mut self) {
        self.remote = true;
        self.forget_all();
    }

    /// Text was put after that of a document that sleeps. It is in no
    /// step, and who follows the text cannot tell what changed.
    pub(super) fn note_append(&mut self) {
        self.forget_redo();
        self.before = None;
        self.began = None;
        self.epoch += 1;
    }

    /// Others edited the text since the buffer began.
    pub(super) fn is_remote(&self) -> bool {
        self.remote
    }

    fn limits(&self) -> (usize, usize) {
        #[cfg(test)]
        if let Some(l) = self.test_limits {
            return l;
        }
        match undo_limit() {
            0 => (usize::MAX, SETTLE_AT),
            limit => (limit, (limit / 4).clamp(SETTLE_AT_LEAST, SETTLE_AT)),
        }
    }

    /// Forgets the oldest steps over the limit, but never the last one,
    /// and none while there are steps to redo: undoing and redoing only
    /// moves them from one side to the other.
    fn trim(&mut self) {
        let (limit, _) = self.limits();
        while self.bytes > limit && self.undo.len() > 1 && self.redo.is_empty() {
            let Some(step) = self.undo.pop_front() else {
                break;
            };
            self.bottom = Some(step.id);
            self.bytes -= step.cost();
        }
    }

    /// Makes marks found in the text of the epoch before ones of the buffer.
    /// False when they are older.
    pub(super) fn bring_here(&self, found: &mut crate::FoundMarks) -> bool {
        match (self.epoch - found.epoch, &self.before) {
            (0, _) => true,
            (1, Some(before)) => {
                found.ranges = moved_ranges(&found.ranges, before);
                for a in &mut found.lines {
                    *a = moved(a, before);
                }
                found.epoch = self.epoch;
                true
            }
            _ => false,
        }
    }

    pub(super) fn add_mark(&self, anchor: Anchor) -> Arc<Mutex<Anchor>> {
        let mark = Arc::new(Mutex::new(anchor));
        let mut marks = lock(&self.marks);
        if marks.len() == marks.capacity() {
            marks.retain(|m| m.strong_count() > 0);
            // room for as many again before the next look
            let room = marks.len().max(8);
            marks.reserve(room);
        }
        marks.push(Arc::downgrade(&mark));
        mark
    }
}

pub(super) fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// The anchor at the place of `a` in `from` for the buffer that began with
/// the text of `from`, however that was edited since.
fn moved(a: &Anchor, from: &BufferSnapshot) -> Anchor {
    let at = from.offset_for_anchor(a);
    let id = from.remote_id();
    match a.bias {
        Bias::Left if at == 0 => Anchor::min_for_buffer(id),
        Bias::Right if at == from.len() => Anchor::max_for_buffer(id),
        // a buffer begins with one insertion of all its text
        bias => Anchor::new(clock::Lamport::new(ReplicaId::LOCAL), at as u32, bias, id),
    }
}

/// The anchor at byte `at` of the text a buffer begins with, before what is
/// typed there.
pub(super) fn anchor_of_beginning(at: usize) -> Anchor {
    let id = BufferId::new(1).expect("1 is a valid buffer id");
    match at {
        0 => Anchor::min_for_buffer(id),
        _ => Anchor::new(
            clock::Lamport::new(ReplicaId::LOCAL),
            at as u32,
            Bias::Left,
            id,
        ),
    }
}

fn moved_ranges(all: &FoundRanges, from: &BufferSnapshot) -> FoundRanges {
    all.iter()
        .map(|(a, b)| (moved(a, from), moved(b, from)))
        .collect()
}

impl Document {
    /// Counts the buffers this document had.
    pub(crate) fn epoch(&self) -> u32 {
        self.settled.epoch
    }

    /// How many anchors move to a new buffer.
    fn anchors(&self) -> usize {
        let found: usize = self.found_marks.iter().map(|m| m.1.len()).sum();
        let ranges: usize = self.ranges.values().map(Vec::len).sum();
        self.bookmarks.len() + 2 * (self.marks.len() + self.changes.len() + found + ranges)
    }

    /// Settles the buffer if its edits weigh enough. Not while an undo
    /// step is open. `typing` goes on in the last undo step, which is only
    /// cut in two when it has grown very long.
    pub(super) fn settle_if_heavy(&mut self, typing: bool) {
        if self.is_heavy(typing) {
            self.settle();
        }
    }

    /// The same right before an edit, after which nothing can be redone:
    /// the steps that could are not settled, only dropped.
    pub(super) fn settle_before_edit(&mut self, typing: bool) {
        if self.is_heavy(typing) {
            self.settle_and(false);
        }
    }

    fn is_heavy(&self, typing: bool) -> bool {
        if self.open_groups > 0 {
            return false;
        }
        let (limit, mut at) = self.settled.limits();
        let steps =
            self.buffer.peek_undo_stack().is_some() || self.buffer.peek_redo_stack().is_some();
        if typing {
            at = at.saturating_mul(4);
        } else if self.settled.remote && steps {
            // settled steps end with the next edit of somebody else, so
            // the buffer keeps them for as long as the limit lets it
            at = at.max(limit);
        }
        // (many marks take a while to move, so that is done less often)
        self.settled.weight >= at && self.settled.weight / ANCHOR_WEIGHT >= self.anchors()
    }

    /// Starts a new buffer over the same text, see the module.
    pub(super) fn settle(&mut self) {
        self.settle_and(true);
    }

    /// `redo`: what was undone can still be done again.
    fn settle_and(&mut self, redo: bool) {
        debug_assert_eq!(self.open_groups, 0);
        self.settled.receive();
        let now = self.buffer.snapshot().clone();
        let clock = self.buffer.lamport_clock;
        let mut sels = std::mem::take(&mut self.steps);
        #[cfg(not(target_arch = "wasm32"))]
        let top = self.buffer.peek_undo_stack().map(|e| e.transaction_id());
        let waiting = self.buffer.peek_redo_stack().map(|e| e.transaction_id());
        let mut undone = Vec::new();
        let mut redone = Vec::new();
        let buffer = Cell::new(new_buffer(now.as_rope().clone(), self.cr_breaks));
        let mut old = std::mem::replace(&mut self.buffer, buffer);
        #[cfg(not(target_arch = "wasm32"))]
        let behind = !redo || waiting.is_none();
        #[cfg(target_arch = "wasm32")]
        let behind = false;
        if !behind {
            undone = take_back(&mut old, &mut sels);
        }
        if redo && waiting.is_some() {
            let edits = old.subscribe();
            let mut found = false;
            while let Some((id, _)) = old.redo() {
                let patch = edits.consume().into_inner().into_iter();
                found |= waiting == Some(id);
                if found {
                    let sel = sels.remove(&id);
                    redone.push(Step::new(id, sel, patch, old.as_rope()));
                }
            }
        }
        if !redo || !redone.is_empty() {
            self.settled.forget_redo();
        }
        let cost = |steps: &[Step]| steps.iter().map(Step::cost).sum::<usize>();
        self.settled.bytes += cost(&undone) + cost(&redone);
        for step in undone.into_iter().rev() {
            let step = self.settled.batched(step);
            self.settled.undo.push_back(step);
        }
        for step in redone {
            let step = self.settled.batched(step);
            self.settled.redo.push_front(step);
        }
        self.settled.trim();
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(top) = top.filter(|_| behind) {
            let steps = std::thread::spawn(move || take_back(&mut old, &mut sels));
            self.settled.coming = Some(Coming { top, steps });
        }
        self.mergeable = None;

        self.born = self.buffer.version();
        // so that the numbers of steps are never used twice
        self.buffer.lamport_clock = clock;

        let bring = |a: &mut Anchor| *a = moved(a, &now);
        self.bookmarks.iter_mut().for_each(bring);
        self.folds.iter_mut().for_each(bring);
        for (_, all) in &mut self.found_marks {
            *all = moved_ranges(all, &now);
        }
        let pairs = (self.marks.iter_mut().map(|(_, a, b)| (a, b)))
            .chain(self.ranges.values_mut().flatten().map(|(a, b)| (a, b)))
            .chain(self.changes.iter_mut().map(|(a, b, _)| (a, b)))
            .chain(self.hidden.iter_mut().map(|(a, b)| (a, b)));
        for (a, b) in pairs {
            bring(a);
            bring(b);
        }
        lock(&self.settled.marks).retain(|m| {
            let Some(mark) = m.upgrade() else {
                return false;
            };
            bring(&mut lock(&mark));
            true
        });

        // Not kept when it is much larger than usual: that is text, and
        // who follows it has most of its work to do again anyway.
        let (_, at) = self.settled.limits();
        let small = self.settled.weight <= at.saturating_mul(8);
        self.settled.before = small.then_some(now);
        self.settled.began = Some(self.revision);
        self.settled.epoch += 1;
        lock(&self.since).clear();
        self.settled.weight = 0;
        self.settled.remote = false;
    }

    /// Undo (or Redo) once the buffer has no more steps of its own.
    pub(super) fn undo_settled(&mut self, redo: bool) -> bool {
        // The steps the buffer could redo come after the settled ones.
        if self.buffer.peek_redo_stack().is_some() {
            self.settle();
        } else {
            self.settle_if_heavy(false);
        }
        self.settled.receive();
        let from = if redo {
            &mut self.settled.redo
        } else {
            &mut self.settled.undo
        };
        let Some(step) = from.pop_back() else {
            return false;
        };
        self.settled.bytes -= step.cost();
        let before = self.rope().clone();
        if self.settled.restored && !step.fits(&before) {
            self.settled.forget_all();
            return false;
        }
        let sel = step.sel.clone();

        let mut edits = Vec::with_capacity(step.splices.len());
        let mut inverse = Vec::with_capacity(step.splices.len());
        let (mut at, mut shift) = (0, 0isize);
        for s in &step.splices {
            let (start, old, new) = (s.start as usize, s.old as usize, s.new as usize);
            edits.push((start..start + old, &step.text[at..at + new]));
            at += new;
            let there = (start as isize + shift) as usize;
            inverse.push(text::Edit {
                old: there..there + new,
                new: start..start + old,
            });
            shift += new as isize - old as isize;
            self.settled.weigh(old, new);
        }
        // the text goes in as it was, whatever the line breaks are now
        self.buffer.set_keep_line_endings(true);
        let tx = self.buffer.start_transaction();
        self.buffer.edit(edits);
        self.buffer.end_transaction();
        self.buffer.set_keep_line_endings(!self.cr_breaks);
        if let Some(tx) = tx {
            self.buffer.forget_transaction(tx);
        }

        self.extra.clear();
        match &sel {
            Some(s) if redo => {
                self.sel = Selection {
                    anchor: s.after.caret,
                    caret: s.after.caret,
                }
            }
            Some(s) => {
                self.sel = s.before;
                self.extra = s.before_extra.clone();
            }
            None => {
                let end = inverse.last().map_or(0, |e| e.old.end);
                let end = self.offset_to_char(end);
                self.sel = Selection {
                    anchor: end,
                    caret: end,
                };
            }
        }
        self.clamp_sel();
        self.mergeable = None;
        self.revision += 1;
        let kind = if redo { StepKind::Redo } else { StepKind::Undo };
        self.last_step = (self.revision, kind);

        let mut back = Step::new(step.id, sel, inverse.into_iter(), &before);
        back.batch = step.batch;
        let back = Arc::new(back);
        self.settled.bytes += back.cost();
        if redo {
            self.settled.undo.push_back(back);
        } else {
            self.settled.redo.push_back(back);
        }
        true
    }
}

impl Change {
    /// This change and then `next`, as one.
    pub fn then(&self, next: &Change) -> Change {
        type At = (usize, usize);
        // `from`, further on by what lies between `a` and `b`
        let on = |from: At, a: At, b: At| {
            if a.0 == b.0 {
                (from.0, from.1 + b.1 - a.1)
            } else {
                (from.0 + b.0 - a.0, b.1)
            }
        };
        let (start, start_point) =
            (self.start, self.start_point).min((next.start, next.start_point));
        let (mut old_end, mut old_end_point) = (self.old_end, self.old_end_point);
        let (mut new_end, mut new_end_point) = (next.new_end, next.new_end_point);
        if next.old_end > self.new_end {
            old_end += next.old_end - self.new_end;
            old_end_point = on(old_end_point, self.new_end_point, next.old_end_point);
        } else {
            new_end += self.new_end - next.old_end;
            new_end_point = on(new_end_point, next.old_end_point, self.new_end_point);
        }
        Change {
            start,
            old_end,
            new_end,
            start_point,
            old_end_point,
            new_end_point,
        }
    }
}

#[cfg(test)]
mod tests;
