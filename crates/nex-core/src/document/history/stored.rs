//! The undo steps of a document on their way to the disk and back, so that
//! Undo goes on after a restart.
//!
//! They are stored in parts, each a file of its own that never changes:
//! [batches](BATCH) of settled steps, and then the head, with the steps that
//! are still in the buffer. While somebody types only the head is written
//! again. A part is known by its [`PartKey`].
//!
//! The steps only tell what changed, so they are of use with the very text
//! they were stored with: the head has its SHA-256. A file that another
//! program changed meanwhile begins without a history.
//!
//! What a part says comes from [`HistoryPart::into_bytes`], which takes a
//! moment and is for another thread. It is not encrypted, and has text that
//! was deleted: whoever writes it to the disk has to see to that.

use super::*;
use crate::asleep::Packed;
use sha2::{Digest, Sha256};
use text::Transaction;

/// A batch of steps is full with this many bytes.
pub(super) const BATCH: usize = 256 * 1024;
/// The bytes of the steps that are stored of a document: the newest.
const MOST: usize = 32 * 1024 * 1024;
/// No part is as long as this when it is unpacked.
const LONGEST: usize = 1 << 30;

const MAGIC: &[u8; 8] = b"NEXUNDO1";

/// Tells the parts of the histories of this run apart: one with the same key
/// has the same content.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct PartKey {
    lineage: u64,
    part: Part,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum Part {
    /// Settled steps from the first to the last.
    Steps {
        redo: bool,
        first: TransactionId,
        last: TransactionId,
        count: usize,
    },
    Head {
        revision: u64,
        epoch: u32,
        saved: Option<Option<TransactionId>>,
        others: Vec<Part>,
    },
}

/// A part of what is to be stored, see [`Document::history_parts`].
pub struct HistoryPart {
    pub key: PartKey,
    content: Content,
}

enum Content {
    /// Somebody has it already.
    Known,
    Steps(Vec<Arc<Step>>),
    Head(Box<Head>),
}

/// A text to compute the digest of.
enum Text {
    /// A branch of the buffer: undoing in it changes nothing in the document.
    Buffer(Box<Buffer>),
    Asleep(Arc<Packed>),
}

struct Head {
    text: Text,
    cr_breaks: bool,
    /// The steps in the buffer: the next to undo first, and the next to redo
    /// first.
    undo: Vec<(Transaction, Option<StepSel>)>,
    redo: Vec<(Transaction, Option<StepSel>)>,
    /// How many of the parts before have steps to undo.
    undo_parts: usize,
    /// How many steps back the file was like the text; negative for steps
    /// that were undone since.
    saved: Option<i64>,
}

// ----- what a part says -----------------------------------------------------

fn put(out: &mut Vec<u8>, mut n: u64) {
    while n >= 0x80 {
        out.push(n as u8 | 0x80);
        n >>= 7;
    }
    out.push(n as u8);
}

fn take(from: &mut &[u8]) -> Option<u64> {
    let mut n = 0u64;
    for shift in (0..64).step_by(7) {
        let (b, rest) = from.split_first()?;
        *from = rest;
        n |= u64::from(b & 0x7f) << shift;
        if b & 0x80 == 0 {
            return Some(n);
        }
    }
    None
}

fn take_usize(from: &mut &[u8]) -> Option<usize> {
    usize::try_from(take(from)?).ok()
}

/// A number of things that take at least a byte each.
fn take_count(from: &mut &[u8]) -> Option<usize> {
    take_usize(from).filter(|n| *n <= from.len())
}

fn put_sel(out: &mut Vec<u8>, s: &Selection) {
    put(out, s.anchor as u64);
    put(out, s.caret as u64);
}

fn take_sel(from: &mut &[u8]) -> Option<Selection> {
    Some(Selection {
        anchor: take_usize(from)?,
        caret: take_usize(from)?,
    })
}

impl Step {
    fn put(&self, out: &mut Vec<u8>) {
        match &self.sel {
            None => out.push(0),
            Some(s) => {
                put(out, 1 + s.before_extra.len() as u64);
                put_sel(out, &s.before);
                put_sel(out, &s.after);
                s.before_extra.iter().for_each(|s| put_sel(out, s));
            }
        }
        put(out, self.splices.len() as u64);
        let mut end = 0;
        for s in &self.splices {
            put(out, u64::from(s.start - end));
            put(out, u64::from(s.old));
            put(out, u64::from(s.new));
            end = s.start + s.old;
        }
        put(out, self.text.len() as u64);
        out.extend_from_slice(self.text.as_bytes());
    }

    fn take(from: &mut &[u8]) -> Option<Step> {
        let sel = match take_count(from)? {
            0 => None,
            n => Some(StepSel {
                before: take_sel(from)?,
                after: take_sel(from)?,
                before_extra: (1..n).map(|_| take_sel(from)).collect::<Option<_>>()?,
            }),
        };
        let (mut end, mut new) = (0u32, 0usize);
        let splices = (0..take_count(from)?)
            .map(|_| {
                let mut next = || u32::try_from(take(from)?).ok();
                let s = Splice {
                    start: end.checked_add(next()?)?,
                    old: next()?,
                    new: next()?,
                };
                end = s.start.checked_add(s.old)?;
                new = new.checked_add(s.new as usize)?;
                Some(s)
            })
            .collect::<Option<Box<[Splice]>>>()?;
        let len = take_usize(from)?;
        let (text, rest) = from.split_at_checked(len)?;
        *from = rest;
        let text = std::str::from_utf8(text).ok()?;
        // each splice begins and ends between two characters
        let mut at = 0;
        let whole = splices.iter().all(|s| {
            at += s.new as usize;
            text.is_char_boundary(at)
        });
        (new == text.len() && whole).then(|| Step {
            id: restored_id(0),
            batch: 0,
            sel,
            splices,
            text: text.into(),
        })
    }

    /// Whether it can be made in this text at all.
    pub(super) fn fits(&self, text: &Rope) -> bool {
        self.splices.iter().all(|s| {
            let (start, end) = (s.start as usize, s.start as usize + s.old as usize);
            end <= text.len() && text.is_char_boundary(start) && text.is_char_boundary(end)
        })
    }
}

fn put_steps<'a>(out: &mut Vec<u8>, steps: impl ExactSizeIterator<Item = &'a Step>) {
    put(out, steps.len() as u64);
    steps.for_each(|s| s.put(out));
}

fn take_steps(from: &mut &[u8]) -> Option<Vec<Step>> {
    (0..take_count(from)?).map(|_| Step::take(from)).collect()
}

fn digest_of(rope: &Rope) -> [u8; 32] {
    let mut hash = Sha256::new();
    rope.chunks().for_each(|c| hash.update(c));
    hash.finalize().into()
}

fn digest_asleep(text: &Packed) -> [u8; 32] {
    let mut hash = Sha256::new();
    text.read(|piece| hash.update(piece));
    hash.finalize().into()
}

/// What the transactions did, the first one last: `buffer` is as it was
/// after them (or as before them, when they were undone).
fn turned_back(buffer: &Buffer, all: Vec<(Transaction, Option<StepSel>)>) -> (Vec<Step>, bool) {
    let mut buffer = buffer.branch();
    let edits = buffer.subscribe();
    let (mut steps, mut bytes) = (Vec::with_capacity(all.len()), 0);
    for (transaction, sel) in all {
        let id = transaction.id;
        buffer.push_transaction(transaction, web_time::Instant::now());
        buffer.undo();
        let patch = edits.consume().into_inner().into_iter();
        let step = Step::new(id, sel, patch, buffer.as_rope());
        bytes += step.cost();
        if bytes > MOST {
            return (steps, false);
        }
        steps.push(step);
    }
    (steps, true)
}

impl Head {
    fn into_bytes(self) -> Vec<u8> {
        let mut out = MAGIC.to_vec();
        let ((undo, all), (redo, all_redo), digest) = match &self.text {
            Text::Asleep(text) => ((Vec::new(), true), (Vec::new(), true), digest_asleep(text)),
            Text::Buffer(b) => (
                turned_back(b, self.undo),
                turned_back(b, self.redo),
                digest_of(b.as_rope()),
            ),
        };
        out.extend(digest);
        // the settled steps are of no use when some after them are left out
        out.push(u8::from(self.cr_breaks) | u8::from(all) << 1 | u8::from(all_redo) << 2);
        put(&mut out, self.undo_parts as u64);
        match self.saved {
            None => out.push(0),
            Some(back) => {
                out.push(if back < 0 { 2 } else { 1 });
                put(&mut out, back.unsigned_abs());
            }
        }
        put_steps(&mut out, undo.iter());
        put_steps(&mut out, redo.iter());
        out
    }
}

impl HistoryPart {
    /// What is to be stored; none for a part that was known. It holds text
    /// of the document, as it is.
    pub fn into_bytes(self) -> Option<Vec<u8>> {
        let bytes = match self.content {
            Content::Known => return None,
            Content::Head(head) => head.into_bytes(),
            Content::Steps(steps) => {
                let mut out = Vec::new();
                put_steps(&mut out, steps.iter().map(|s| &**s));
                out
            }
        };
        Some(lz4_flex::compress_prepend_size(&bytes))
    }
}

// ----- from the document ----------------------------------------------------

/// The batches in a list of steps, by their places. `back`: the newest first.
fn batches(steps: &VecDeque<Arc<Step>>, back: bool) -> Vec<std::ops::Range<usize>> {
    let mut found = Vec::new();
    let mut at = 0;
    while let Some(step) = steps.get(at) {
        let batch = step.batch;
        let end = steps.partition_point(|s| match back {
            true => s.batch >= batch,
            false => s.batch <= batch,
        });
        found.push(at..end);
        at = end;
    }
    found
}

impl Document {
    /// The undo steps as they are to be stored, in parts and in their order.
    /// `known` tells which parts somebody has stored already; what is in
    /// them is not looked at again. None when there is nothing to store: no
    /// steps, or steps that others' edits lie between.
    ///
    /// Whether they may be stored is for the caller to know
    /// ([`Document::is_encrypted`]).
    pub fn history_parts(&mut self, known: &dyn Fn(&PartKey) -> bool) -> Option<Vec<HistoryPart>> {
        if self.is_outside() || self.settled.is_remote() || !(self.can_undo() || self.can_redo()) {
            return None;
        }
        self.settled.receive();
        let settled = &self.settled;
        let mut parts = Vec::new();
        let mut add = |steps: &VecDeque<Arc<Step>>, places: Vec<std::ops::Range<usize>>, redo| {
            for place in places {
                let part = Part::Steps {
                    redo,
                    first: steps[place.start].id,
                    last: steps[place.end - 1].id,
                    count: place.len(),
                };
                let key = self.part_key(part);
                let content = match known(&key) {
                    true => Content::Known,
                    false => Content::Steps(steps.range(place).cloned().collect()),
                };
                parts.push(HistoryPart { key, content });
            }
        };
        let mut undo = batches(&settled.undo, false);
        if settled.bytes > MOST {
            // the newest batches that there is room for
            let mut bytes = 0;
            let fits = (undo.iter().rev())
                .take_while(|place| {
                    let steps = settled.undo.range((*place).clone());
                    bytes += steps.map(|s| s.cost()).sum::<usize>();
                    bytes <= MOST
                })
                .count();
            undo.drain(..undo.len() - fits);
        }
        let undo_parts = undo.len();
        add(&settled.undo, undo, false);
        add(&settled.redo, batches(&settled.redo, true), true);

        let head = Part::Head {
            revision: self.revision,
            epoch: settled.epoch,
            saved: self.saved_top,
            others: parts.iter().map(|p| p.key.part.clone()).collect(),
        };
        let key = self.part_key(head);
        let content = match known(&key) {
            true => Content::Known,
            false => Content::Head(Box::new(self.history_head(undo_parts))),
        };
        parts.push(HistoryPart { key, content });
        // the texts of a sealed document's steps cannot be had: they were
        // stored before
        let known = |p: &HistoryPart| matches!(p.content, Content::Known);
        (!settled.is_sealed() || parts.iter().all(known)).then_some(parts)
    }

    fn part_key(&self, part: Part) -> PartKey {
        PartKey {
            lineage: self.lineage,
            part,
        }
    }

    fn history_head(&self, undo_parts: usize) -> Head {
        let (text, undo, redo) = match self.buffer.asleep_text() {
            // its steps are all settled
            Some(packed) => (Text::Asleep(packed), Vec::new(), Vec::new()),
            None => {
                let (undo, redo) = self.buffer_steps();
                (Text::Buffer(Box::new(self.buffer.branch())), undo, redo)
            }
        };
        let saved = self.saved_top.and_then(|saved| {
            let is_it = |id: TransactionId| saved == Some(id);
            let own = undo.iter().map(|(t, _)| t.id);
            let mut back = own.chain(self.settled.undo.iter().rev().map(|s| s.id));
            let forth = redo.iter().map(|(t, _)| t.id);
            let mut forth = forth.chain(self.settled.redo.iter().rev().map(|s| s.id));
            if let Some(n) = back.position(is_it) {
                return Some(n as i64);
            }
            if saved == self.settled.bottom {
                return Some((undo.len() + self.settled.undo.len()) as i64);
            }
            forth.position(is_it).map(|n| -(n as i64) - 1)
        });
        Head {
            text,
            cr_breaks: self.cr_breaks,
            undo,
            redo,
            undo_parts,
            saved,
        }
    }

    /// The transactions in the buffer: the next to undo first, and the next
    /// to redo first.
    #[allow(clippy::type_complexity)]
    fn buffer_steps(
        &self,
    ) -> (
        Vec<(Transaction, Option<StepSel>)>,
        Vec<(Transaction, Option<StepSel>)>,
    ) {
        // Every transaction has a newer number than those before it, so
        // that what was undone comes after all that was not.
        let mut ids: Vec<TransactionId> = self.steps.keys().copied().collect();
        ids.extend(self.group.as_ref().map(|g| g.0));
        ids.sort_unstable();
        ids.dedup();
        let top = self.buffer.peek_undo_stack().map(|e| e.transaction_id());
        let undone = ids.partition_point(|id| Some(*id) <= top);
        let step = |id: &TransactionId| {
            let transaction = self.buffer.get_transaction(*id)?;
            let made = !transaction.edit_ids.is_empty();
            made.then(|| (transaction.clone(), self.steps.get(id).cloned()))
        };
        let (undo, redo) = ids.split_at(undone);
        (
            undo.iter().rev().filter_map(step).collect(),
            redo.iter().filter_map(step).collect(),
        )
    }
}

// ----- and back -------------------------------------------------------------

/// Steps from the disk. Their numbers are of a replica that there is none
/// of, and never those of a step made in this run.
fn restored_id(n: usize) -> TransactionId {
    clock::Lamport {
        replica_id: ReplicaId::new(u16::MAX),
        value: n as u32,
    }
}

/// The undo steps of an earlier run.
pub struct StoredHistory {
    /// The next to undo last.
    undo: Vec<Step>,
    /// The next to redo last.
    redo: Vec<Step>,
    saved: Option<i64>,
    cr_breaks: bool,
    digest: [u8; 32],
}

/// A document as it was opened: where its [`StoredHistory`] belongs.
pub struct HistoryPlace {
    rope: Rope,
    cr_breaks: bool,
    state: TextState,
    unsaved_marks: u64,
}

impl StoredHistory {
    /// Reads what [`HistoryPart::into_bytes`] gave for each part, in their
    /// order. None when it is damaged.
    pub fn read(parts: &[Vec<u8>]) -> Option<StoredHistory> {
        let unpack = |part: &Vec<u8>| {
            let size = u32::from_le_bytes(*part.first_chunk::<4>()?);
            ((size as usize) < LONGEST).then_some(())?;
            lz4_flex::decompress_size_prepended(part).ok()
        };
        let (head, others) = parts.split_last()?;
        let head = unpack(head)?;
        let mut from = head.strip_prefix(MAGIC)?;
        let (digest, rest) = from.split_first_chunk::<32>()?;
        let (flags, rest) = rest.split_first()?;
        from = rest;
        let undo_parts = take_usize(&mut from)?;
        let saved = match take(&mut from)? {
            0 => None,
            1 => Some(i64::try_from(take(&mut from)?).ok()?),
            _ => Some(-i64::try_from(take(&mut from)?).ok()?),
        };
        let mut newest = take_steps(&mut from)?;
        let mut next = take_steps(&mut from)?;

        let steps = |parts: &[Vec<u8>]| -> Option<Vec<Step>> {
            let parts = parts.iter().map(|p| take_steps(&mut &*unpack(p)?));
            Some(
                parts
                    .collect::<Option<Vec<_>>>()?
                    .into_iter()
                    .flatten()
                    .collect(),
            )
        };
        let (undo_parts, redo_parts) = others.split_at_checked(undo_parts)?;
        let older = |is_whole: bool, parts| match is_whole {
            true => steps(parts),
            false => Some(Vec::new()),
        };
        let mut undo = older(flags & 2 != 0, undo_parts)?;
        newest.reverse();
        undo.append(&mut newest);
        let mut redo = older(flags & 4 != 0, redo_parts)?;
        next.reverse();
        redo.append(&mut next);
        Some(StoredHistory {
            undo,
            redo,
            saved,
            cr_breaks: flags & 1 != 0,
            digest: *digest,
        })
    }

    /// Whether it is of the text that the document was opened with. This
    /// takes a moment for a long one.
    pub fn fits(&self, place: &HistoryPlace) -> bool {
        self.cr_breaks == place.cr_breaks && self.digest == digest_of(&place.rope)
    }
}

impl Document {
    /// Where the history of an earlier run goes. Only for a document that
    /// was just opened and not edited yet.
    pub fn history_place(&self) -> Option<HistoryPlace> {
        let is_new = !self.is_outside()
            && !self.is_asleep()
            && self.is_fresh()
            && self.settled.epoch == 0
            && !self.settled.is_remote();
        is_new.then(|| HistoryPlace {
            rope: self.rope().clone(),
            cr_breaks: self.cr_breaks,
            state: self.text_state(),
            unsaved_marks: self.unsaved_marks,
        })
    }

    /// Puts the steps of an earlier run, which [fit](StoredHistory::fits)
    /// `place`, before those of this run: the document may have been edited
    /// since it was opened, and then only what can be redone is lost. False
    /// when they have no place any more: the document was loaded again, or
    /// others edit it.
    pub fn bring_back_history(&mut self, history: StoredHistory, place: &HistoryPlace) -> bool {
        let settled = &self.settled;
        if place.state.lineage != self.lineage
            || settled.epoch != 0
            || settled.is_remote()
            || settled.can_undo()
            || settled.can_redo()
        {
            return false;
        }
        let untouched = self.is_asleep() || self.is_fresh();
        let StoredHistory {
            undo,
            mut redo,
            saved,
            ..
        } = history;
        if !untouched {
            redo.clear();
        }
        let began = self.settled.bottom;
        let bottom = restored_id(0);
        // the steps by their age, and the state after each
        let mut states = vec![bottom];
        let now = undo.len();
        let settled = &mut self.settled;
        for (n, mut step) in undo.into_iter().chain(redo.into_iter().rev()).enumerate() {
            step.id = restored_id(n + 1);
            states.push(step.id);
            let step = settled.batched(step);
            settled.bytes += step.cost();
            match n < now {
                true => settled.undo.push_back(step),
                false => settled.redo.push_front(step),
            }
        }
        settled.bottom = Some(bottom);
        settled.restored = true;
        let top = settled.top();
        settled.trim();
        if self.saved_top == Some(began) {
            self.saved_top = Some(top);
        } else if self.saved_top.is_none() && self.unsaved_marks == place.unsaved_marks {
            // the file is as it was so many steps ago
            let state = saved.and_then(|back| usize::try_from(now as i64 - back).ok());
            self.saved_top = state.and_then(|n| states.get(n)).map(|id| Some(*id));
        }
        true
    }
}
