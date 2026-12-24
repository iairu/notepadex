//! A shared document: the CRDT every participant has of it, and its way
//! into and out of the document in the editor.

use crate::wire::{lamport, version_of, DocId, DocInfo, Op, PersonId, Place, Sel, Version};
use nex_core::clock::Lamport;
use nex_core::panics::quietly;
use nex_core::text::{Anchor, Bias, Buffer, BufferId, LineEnding, ReplicaId, Rope};
use nex_core::{Document, TextState};
use std::ops::Range;

/// Edits of a text: byte ranges and what takes their place.
pub type Edits = Vec<(Range<usize>, String)>;

/// Somebody sent edits that do not fit the text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Damaged;

pub struct Shared {
    pub id: DocId,
    pub info: DocInfo,
    me: PersonId,
    buffer: Buffer,
    /// The document when both texts were last the same.
    synced: Option<TextState>,
    /// Edits of others that are not in yet.
    inbox: Vec<Op>,
}

fn buffer_id() -> BufferId {
    BufferId::new(1).expect("1 is a valid buffer id")
}

impl Shared {
    /// `base` is the text of the document's rope when it was shared.
    pub fn new(id: DocId, info: DocInfo, me: PersonId, base: &str) -> Shared {
        let mut buffer = Buffer::new_normalized(
            ReplicaId::new(me),
            buffer_id(),
            LineEnding::Unix,
            Rope::from(base),
        );
        // the line breaks are the document's business
        buffer.set_keep_line_endings(true);
        Shared {
            id,
            info,
            me,
            buffer,
            synced: None,
            inbox: Vec::new(),
        }
    }

    pub fn text(&self) -> String {
        self.buffer.text()
    }

    /// The edits that arrived here, those waiting for the next sync
    /// included.
    pub fn seen(&self) -> Version {
        let mut v = version_of(&self.buffer.version());
        for op in &self.inbox {
            match v.iter_mut().find(|(by, _)| *by == op.by) {
                Some(have) => have.1 = have.1.max(op.time),
                None => v.push((op.by, op.time)),
            }
        }
        v
    }

    /// The text as it was at `version`; None while edits of it are not in.
    pub fn text_at(&self, version: &Version) -> Option<String> {
        let mut version: nex_core::clock::Global =
            version.iter().map(|&(by, t)| lamport(by, t)).collect();
        // the text it began with, unless there was none
        let (now, base) = (self.buffer.version(), lamport(0, 1));
        if now.observed(base) {
            version.observe(base);
        }
        now.observed_all(&version)
            .then(|| self.buffer.rope_for_version(&version).to_string())
    }

    /// Makes `edits` in a document that is not open here, and has no news;
    /// returns them, to send.
    pub fn rewrite(&mut self, edits: &Edits) -> Option<Op> {
        if edits.is_empty() {
            return None;
        }
        let op = self
            .buffer
            .edit(edits.iter().map(|(r, t)| (r.clone(), t.as_str())));
        Op::from_text(&op)
    }

    /// Puts an edit of somebody else in line for the next sync.
    pub fn receive(&mut self, op: Op) {
        self.inbox.push(op);
    }

    pub fn has_news(&self) -> bool {
        !self.inbox.is_empty()
    }

    /// The edits made here that a side with `version` lacks.
    pub fn mine_since(&self, version: &Version) -> Vec<Op> {
        let seen = version
            .iter()
            .find(|(by, _)| *by == self.me)
            .map_or(0, |v| v.1);
        self.buffer
            .operations()
            .iter()
            .filter(|(t, _)| t.replica_id.as_u16() == self.me && t.value > seen)
            .filter_map(|(_, op)| Op::from_text(op))
            .collect()
    }

    /// Declares that `doc` has the shared text now, as when it was made
    /// from it.
    pub fn attach(&mut self, doc: &Document) {
        self.synced = Some(doc.text_state());
    }

    /// Brings the document in the editor and the shared text together.
    /// Returns the edit made here since the last time, to send, and
    /// whether edits of others went into the document. With `can_edit`
    /// off, edits made here are taken back instead.
    pub fn sync(
        &mut self,
        doc: &mut Document,
        can_edit: bool,
    ) -> Result<(Option<Op>, bool), Damaged> {
        let mine = self.changes_in(doc);
        let mut sent = None;
        let mut changed = false;
        if !mine.is_empty() {
            if can_edit {
                let op = self
                    .buffer
                    .edit(mine.iter().map(|(r, t)| (r.clone(), t.as_str())));
                sent = Op::from_text(&op);
            } else {
                doc.apply_remote_edits(&self.reverse(&mine));
                changed = true;
            }
        }
        let theirs = self.take_inbox()?;
        if !theirs.is_empty() {
            doc.apply_remote_edits(&theirs);
            changed = true;
        }
        debug_assert_eq!(doc.rope().len(), self.buffer.len());
        self.attach(doc);
        Ok((sent, changed))
    }

    /// Takes in the edits of others while the document is not open here.
    pub fn sync_closed(&mut self) -> Result<(), Damaged> {
        self.synced = None;
        self.take_inbox().map(|_| ())
    }

    fn take_inbox(&mut self) -> Result<Edits, Damaged> {
        if self.inbox.is_empty() {
            return Ok(Vec::new());
        }
        let ops: Vec<_> = self.inbox.drain(..).map(Op::into_text).collect();
        let before = self.buffer.version();
        // The buffer trusts its operations, and panics on one that does
        // not fit. The document in the editor is another buffer, so a
        // hostile participant can end the session but not harm the text.
        quietly(|| {
            self.buffer.apply_ops(ops);
            self.buffer
                .edits_since::<usize>(&before)
                .map(|e| {
                    let new = self.buffer.text_for_range(e.new.clone()).collect();
                    (e.old, new)
                })
                .collect()
        })
        .ok_or(Damaged)
    }

    /// What changed in the document since the last sync.
    fn changes_in(&self, doc: &Document) -> Edits {
        let Some(then) = &self.synced else {
            return difference(&self.buffer.text(), &doc.rope().to_string());
        };
        if doc.is_state(then) {
            return Vec::new();
        }
        match doc.edits_since(then) {
            Some(edits) => edits
                .into_iter()
                .map(|(old, new)| (old, doc.buffer().text_for_range(new).collect()))
                .collect(),
            // the document was loaded again: the part that differs
            None => difference(&self.buffer.text(), &doc.rope().to_string()),
        }
    }

    /// The edits that take `edits` of the shared text back again.
    fn reverse(&self, edits: &Edits) -> Edits {
        let mut shift = 0isize;
        edits
            .iter()
            .map(|(r, t)| {
                let start = (r.start as isize + shift) as usize;
                shift += t.len() as isize - r.len() as isize;
                let old = self.buffer.text_for_range(r.clone()).collect();
                (start..start + t.len(), old)
            })
            .collect()
    }

    /// The place of byte `offset`, with the character before it (or after
    /// it with `right`).
    pub fn place(&self, offset: usize, right: bool) -> Place {
        let bias = if right { Bias::Right } else { Bias::Left };
        let a = self
            .buffer
            .anchor_at(self.buffer.clip_offset(offset, Bias::Left), bias);
        let t = a.timestamp();
        Place {
            by: t.replica_id.as_u16(),
            time: t.value,
            offset: a.offset,
            right,
        }
    }

    /// The selection from byte `anchor` to the caret at `caret`.
    pub fn sel(&self, anchor: usize, caret: usize) -> Sel {
        Sel {
            anchor: self.place(anchor, anchor < caret),
            caret: self.place(caret, caret < anchor),
        }
    }

    /// Where a place is now; None when it is in text not here yet.
    pub fn offset(&self, p: &Place) -> Option<usize> {
        let bias = if p.right { Bias::Right } else { Bias::Left };
        let time = Lamport {
            value: p.time,
            replica_id: ReplicaId::new(p.by),
        };
        let a = Anchor::new(time, p.offset, bias, buffer_id());
        if !self.buffer.can_resolve(&a) {
            return None;
        }
        let at = quietly(|| self.buffer.offset_for_anchor(&a))?;
        Some(
            self.buffer
                .clip_offset(at.min(self.buffer.len()), Bias::Left),
        )
    }
}

/// The one part in which two texts differ.
fn difference(old: &str, new: &str) -> Edits {
    if old == new {
        return Vec::new();
    }
    let mut start = old
        .bytes()
        .zip(new.bytes())
        .take_while(|(a, b)| a == b)
        .count();
    while !old.is_char_boundary(start) || !new.is_char_boundary(start) {
        start -= 1;
    }
    let mut end = old[start..]
        .bytes()
        .rev()
        .zip(new[start..].bytes().rev())
        .take_while(|(a, b)| a == b)
        .count();
    while !old.is_char_boundary(old.len() - end) || !new.is_char_boundary(new.len() - end) {
        end -= 1;
    }
    vec![(
        start..old.len() - end,
        new[start..new.len() - end].to_string(),
    )]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn info() -> DocInfo {
        DocInfo {
            name: "a.txt".into(),
            eol: "lf".into(),
            language: None,
        }
    }

    fn pair(text: &str) -> (Shared, Document, Shared, Document) {
        let a = Document::from_bytes(text.as_bytes());
        let b = Document::from_bytes(text.as_bytes());
        let mut sa = Shared::new(1, info(), 8, text);
        let mut sb = Shared::new(1, info(), 9, text);
        sa.attach(&a);
        sb.attach(&b);
        (sa, a, sb, b)
    }

    #[test]
    fn edits_at_once_converge() {
        let (mut sa, mut a, mut sb, mut b) = pair("hello\r\nworld\r\n");
        a.set_caret(5, false);
        a.type_text(" Ann");
        b.set_caret(5, false);
        b.type_text(" Bob ž");
        b.replace_range(0, 1, "J");
        let (oa, _) = sa.sync(&mut a, true).unwrap();
        let (ob, _) = sb.sync(&mut b, true).unwrap();
        sa.receive(ob.unwrap());
        sb.receive(oa.unwrap());
        assert!(sa.sync(&mut a, true).unwrap().1);
        assert!(sb.sync(&mut b, true).unwrap().1);
        assert_eq!(a.text(), b.text());
        assert!(a.text().contains(" Ann") && a.text().contains(" Bob ž"));
        assert!(a.text().starts_with("Jello"));
        // undo takes back one's own work only
        assert!(a.undo());
        let (o, _) = sa.sync(&mut a, true).unwrap();
        sb.receive(o.unwrap());
        sb.sync(&mut b, true).unwrap();
        assert_eq!(a.text(), b.text());
        assert_eq!(b.text(), "Jello Bob ž\r\nworld\r\n");
    }

    #[test]
    fn a_reloaded_document_goes_on() {
        let (mut sa, mut a, mut sb, mut b) = pair("one\ntwo\nthree\n");
        a = {
            let mut fresh = Document::from_bytes("one\n2ž\nthree\n".as_bytes());
            fresh.path = a.path.take();
            fresh
        };
        let (o, _) = sa.sync(&mut a, true).unwrap();
        sb.receive(o.unwrap());
        sb.sync(&mut b, true).unwrap();
        assert_eq!(b.text(), "one\n2ž\nthree\n");
    }

    #[test]
    fn a_viewer_cannot_change_the_text() {
        let (_, _, mut sb, mut b) = pair("read only");
        b.replace_range(0, 4, "write");
        b.type_text("x");
        let (o, changed) = sb.sync(&mut b, false).unwrap();
        assert!(o.is_none() && changed);
        assert_eq!(b.text(), "read only");
    }

    #[test]
    fn places_follow_the_text() {
        let (mut sa, mut a, mut sb, mut b) = pair("abc def");
        let sel = sa.sel(4, 7);
        b.replace_range(0, 0, ">> ");
        let (o, _) = sb.sync(&mut b, true).unwrap();
        assert_eq!(sb.offset(&sel.anchor), Some(7));
        assert_eq!(sb.offset(&sel.caret), Some(10));
        // a place in text that has not arrived
        let late = sb.sel(1, 1);
        assert_eq!(sa.offset(&late.caret), None);
        sa.receive(o.unwrap());
        sa.sync(&mut a, true).unwrap();
        assert_eq!(sa.offset(&late.caret), Some(1));
        // nonsense is no panic
        let p = Place {
            by: 9,
            time: 1,
            offset: 4_000_000,
            right: false,
        };
        let _ = sa.offset(&p);
    }

    #[test]
    fn damaged_edits_do_not_harm_the_document() {
        let (mut sa, mut a, ..) = pair("abc");
        sa.receive(Op {
            by: 9,
            time: 5,
            version: vec![(0, 1)],
            edits: vec![(500, 900, "x".into())],
        });
        assert!(sa.sync(&mut a, true).is_err());
        assert_eq!(a.text(), "abc");
    }

    #[test]
    fn difference_respects_characters() {
        assert_eq!(difference("a", "a"), vec![]);
        assert_eq!(difference("žx", "šx"), vec![(0..2, "š".into())]);
        assert_eq!(difference("aa", "aaa"), vec![(2..2, "a".into())]);
        assert_eq!(difference("", "é"), vec![(0..0, "é".into())]);
    }

    /// Three people edit, undo and redo at random, with everything late.
    #[test]
    fn random_editing_converges() {
        let mut seed = 0x2545_f491_4f6c_dd1du64;
        let mut rnd = move |n: usize| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed % n.max(1) as u64) as usize
        };
        for _ in 0..40 {
            let base = "The quick brown fox\r\njumps over\nthe lazy dög.\r\n";
            let mut people: Vec<(Shared, Document)> = (0..3)
                .map(|i| {
                    let d = Document::from_bytes(base.as_bytes());
                    let mut s = Shared::new(1, info(), 8 + i, base);
                    s.attach(&d);
                    (s, d)
                })
                .collect();
            // the hub: one order for all, delivered up to some point
            let mut log: Vec<Op> = Vec::new();
            let mut got = [0usize; 3];
            for step in 0..120 {
                let i = rnd(3);
                let len = people[i].1.len_chars();
                let d = &mut people[i].1;
                match rnd(8) {
                    0 => {
                        d.undo();
                    }
                    1 => {
                        d.redo();
                    }
                    2 => {
                        let a = rnd(len + 1);
                        d.replace_range(a, (a + rnd(6)).min(len), "");
                    }
                    3 => {
                        let a = rnd(len + 1);
                        d.set_caret(a, false);
                        d.new_line(false);
                    }
                    _ => {
                        if rnd(3) == 0 {
                            d.set_caret(rnd(len + 1), false);
                        }
                        d.type_text(["a", "ž", "語", "xyz"][rnd(4)]);
                    }
                }
                let last = step == 119;
                for j in 0..3 {
                    if last || j == i || rnd(4) == 0 {
                        let (s, d) = &mut people[j];
                        let until = if last {
                            log.len()
                        } else {
                            got[j] + rnd(log.len() - got[j] + 1)
                        };
                        for op in &log[got[j]..until] {
                            if op.by != 8 + j as u16 {
                                s.receive(op.clone());
                            }
                        }
                        got[j] = until;
                        log.extend(s.sync(d, true).unwrap().0);
                    }
                }
            }
            for j in 0..3 {
                let (s, d) = &mut people[j];
                for op in &log[got[j]..] {
                    if op.by != 8 + j as u16 {
                        s.receive(op.clone());
                    }
                }
                assert!(s.sync(d, true).unwrap().0.is_none());
                assert_eq!(s.text(), d.rope().to_string());
            }
            assert_eq!(people[0].1.text(), people[1].1.text());
            assert_eq!(people[1].1.text(), people[2].1.text());
        }
    }
}
