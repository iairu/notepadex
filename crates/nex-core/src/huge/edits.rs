//! The unsaved changes of a [`HugeDoc`] as bytes, to be kept on the disk
//! while the document is open, and the document made from them again.
//!
//! What is kept begins with a [`Head`]: which file, and how it was. Then
//! come the changes one by one, as they were made ([`HugeDoc::take_edits`]),
//! so that a keystroke costs a few bytes and undo is there again too. Most
//! are what was put where. A Replace All, and what cannot be told as a step
//! from the changes before it, is the list of all pieces.
//!
//! Everything is told in places of the file as it is on the disk ("the
//! base"). Saving makes another base, and what is kept begins anew. A crash
//! may come between the two: [`Edit::Saving`] is kept right before the new
//! file takes the place of the old one, and says that a file with this stamp
//! has the first so many changes in it.
//!
//! Numbers are in LEB128. A part that was cut short is left out, and what
//! was before it counts.

use super::*;

/// How much of the beginning and the end of the file is kept, to tell a file
/// that grew from another one.
const SAMPLE: u64 = 4096;
/// The most text of a file that was saved over that is kept.
const MAX_OLD: u64 = 1 << 30;
/// The most pieces of text, and the most of it, that
/// [`Recovered::Changed`] gives back.
const MAX_INSERTED: (usize, usize) = (10_000, 16 << 20);

const VERSION: u8 = 1;

/// A change of the document.
pub enum Edit {
    Put {
        goes_on: bool,
        step: bool,
        /// The selection before it, as with the others.
        sel: Select,
        range: Range<u64>,
        bytes: Arc<[u8]>,
    },
    Undo(Select),
    Redo(Select),
    #[doc(hidden)]
    All(Box<All>),
    Encoding(Encoding),
    /// A file with this stamp has the first `count` changes in it.
    Saving {
        count: u64,
        stamp: Stamp,
    },
}

/// The document anew, as pieces of the base.
pub struct All {
    step: bool,
    sel: Select,
    to: Snapshot,
    base: Option<SumTree<Piece>>,
}

/// The changes that were not taken yet, and the undo steps there would be if
/// the document were made from what was kept: the states they lead to.
#[derive(Default)]
pub(super) struct Log {
    pub edits: Vec<Edit>,
    undo: Vec<u64>,
    redo: Vec<u64>,
}

impl Log {
    /// The text is another one than that of `state` from now on.
    pub fn changed(&mut self, state: u64, step: bool) {
        if step {
            self.undo.push(state);
            if self.undo.len() > MAX_UNDO {
                self.undo.remove(0);
            }
        }
        self.redo.clear();
    }

    /// Undo or redo led from the state `from` to `to`. False when that is
    /// no step there: the pieces have to be told.
    pub fn goes_to(&mut self, to: u64, from: u64, sel: Select) -> bool {
        if self.undo.last() == Some(&to) {
            self.undo.pop();
            self.redo.push(from);
            self.edits.push(Edit::Undo(sel));
            true
        } else if self.redo.last() == Some(&to) {
            self.redo.pop();
            self.undo.push(from);
            self.edits.push(Edit::Redo(sel));
            true
        } else {
            self.changed(from, true);
            false
        }
    }
}

// ----- writing ----------------------------------------------------------------

fn number(out: &mut impl Write, mut n: u64) -> io::Result<()> {
    let mut bytes = [0; 10];
    let mut len = 0;
    loop {
        bytes[len] = (n & 0x7F) as u8;
        n >>= 7;
        if n == 0 {
            break;
        }
        bytes[len] |= 0x80;
        len += 1;
    }
    out.write_all(&bytes[..=len])
}

fn blob(out: &mut impl Write, bytes: &[u8]) -> io::Result<()> {
    number(out, bytes.len() as u64)?;
    out.write_all(bytes)
}

fn select(out: &mut impl Write, sel: Select) -> io::Result<()> {
    number(out, sel.anchor)?;
    number(out, sel.caret)
}

fn nanos(time: SystemTime) -> u64 {
    time.duration_since(SystemTime::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos() as u64)
}

fn write_stamp(out: &mut impl Write, stamp: Stamp) -> io::Result<()> {
    number(out, nanos(stamp.0))?;
    number(out, stamp.1)
}

fn write_encoding(out: &mut impl Write, encoding: Encoding) -> io::Result<()> {
    let (kind, page) = match encoding {
        Encoding::Ansi => (0, 0),
        Encoding::Utf8 => (1, 0),
        Encoding::Utf8Bom => (2, 0),
        Encoding::Utf16BeBom => (3, 0),
        Encoding::Utf16LeBom => (4, 0),
        Encoding::CodePage(page) => (5, page),
    };
    number(out, kind)?;
    number(out, page.into())
}

/// The file that changes are kept of.
pub struct Head {
    pub path: PathBuf,
    /// When it was changed (nanoseconds since 1970) and its size.
    stamp: (u64, u64),
    encoding: Encoding,
    eol: Eol,
    /// Its beginning and its end.
    samples: [Vec<u8>; 2],
}

impl Head {
    pub fn write(&self, out: &mut impl Write) -> io::Result<()> {
        out.write_all(&[VERSION])?;
        blob(out, self.path.to_string_lossy().as_bytes())?;
        number(out, self.stamp.0)?;
        number(out, self.stamp.1)?;
        write_encoding(out, self.encoding)?;
        let eol = match self.eol {
            Eol::Windows => 0,
            Eol::Unix => 1,
            Eol::Mac => 2,
        };
        number(out, eol)?;
        blob(out, &self.samples[0])?;
        blob(out, &self.samples[1])
    }
}

/// Where the text of a piece is.
enum Part<'a> {
    /// At this offset of the base.
    Base(u64, u64, Option<u64>),
    Text(&'a Arc<[u8]>, usize, u64),
    /// Only in the file that was saved over.
    Old(u64, u64),
}

/// Tells the pieces of `tree` as parts of the base. Both came from the same
/// file, whose parts are in both in the order they have there.
fn rebase<'a>(
    tree: &'a SumTree<Piece>,
    base: Option<&SumTree<Piece>>,
    mut to: impl FnMut(Part<'a>) -> io::Result<()>,
) -> io::Result<()> {
    // what follows on in the base is one part
    let mut run: Option<(u64, u64, Option<u64>)> = None;
    let mut tell = |part: Part<'a>| {
        if let Part::Base(at, len, newlines) = part {
            match &mut run {
                Some(r) if r.0 + r.1 == at => {
                    r.1 += len;
                    r.2 = r.2.zip(newlines).map(|(a, b)| a + b);
                    return Ok(());
                }
                _ => {}
            }
            if let Some((at, len, n)) = run.replace((at, len, newlines)) {
                to(Part::Base(at, len, n))?;
            }
            return Ok(());
        }
        if let Some((at, len, n)) = run.take() {
            to(Part::Base(at, len, n))?;
        }
        to(part)
    };
    let mut pieces = base.into_iter().flat_map(|b| b.iter());
    let mut now = pieces.next();
    // where `now` begins in the base
    let mut at = 0;
    for p in tree.iter() {
        match (&p.text, base) {
            (Text::File(o), None) => tell(Part::Base(*o, p.len, p.newlines))?,
            (Text::File(o), Some(_)) => {
                let (mut from, end) = (*o, o + p.len);
                while from < end {
                    let Some(b) = now else {
                        tell(Part::Old(from, end - from))?;
                        break;
                    };
                    let Text::File(there) = b.text else {
                        at += b.len;
                        now = pieces.next();
                        continue;
                    };
                    if there + b.len <= from {
                        at += b.len;
                        now = pieces.next();
                        continue;
                    }
                    if there > from {
                        let gone = there.min(end) - from;
                        tell(Part::Old(from, gone))?;
                        from += gone;
                        continue;
                    }
                    let len = (there + b.len).min(end) - from;
                    let newlines = p.newlines.filter(|_| len == p.len);
                    tell(Part::Base(at + from - there, len, newlines))?;
                    from += len;
                    if from == there + b.len {
                        at += b.len;
                        now = pieces.next();
                    }
                }
            }
            (Text::Added(bytes, o), _) => {
                // typed text that was saved is in the base as well
                let same = |b: &Piece| match &b.text {
                    Text::Added(theirs, there)
                        if Arc::ptr_eq(theirs, bytes)
                            && there <= o
                            && o + p.len as usize <= there + b.len as usize =>
                    {
                        Some((o - there) as u64)
                    }
                    _ => None,
                };
                match now.and_then(same) {
                    Some(skip) => {
                        tell(Part::Base(at + skip, p.len, p.newlines))?;
                        // the same text may come many times, one after the
                        // other
                        if now.is_some_and(|b| skip + p.len == b.len) {
                            at += p.len + skip;
                            now = pieces.next();
                        }
                    }
                    None => tell(Part::Text(bytes, *o, p.len))?,
                }
            }
        }
    }
    if let Some((at, len, n)) = run {
        to(Part::Base(at, len, n))?;
    }
    Ok(())
}

impl All {
    fn write(&self, out: &mut impl Write) -> io::Result<()> {
        number(out, self.step.into())?;
        select(out, self.sel)?;
        let mut last: Option<(*const u8, usize, u64)> = None;
        let mut old = 0;
        rebase(&self.to.tree, self.base.as_ref(), |part| match part {
            Part::Base(at, len, newlines) => {
                number(out, 1)?;
                number(out, at)?;
                number(out, len)?;
                number(out, newlines.map_or(0, |n| n + 1))
            }
            Part::Text(bytes, o, len) => {
                // Replace All puts the same text in many places
                let this = Some((bytes.as_ptr(), o, len));
                if last == this {
                    return number(out, 3);
                }
                last = this;
                number(out, 2)?;
                blob(out, &bytes[o..o + len as usize])
            }
            Part::Old(mut at, mut len) => {
                last = None;
                old += len;
                if old > MAX_OLD {
                    return Err(io::ErrorKind::FileTooLarge.into());
                }
                let mut buf = Vec::new();
                while len > 0 {
                    let n = len.min(CHUNK);
                    buf.resize(n as usize, 0);
                    self.to.source.read_exact(at, &mut buf)?;
                    number(out, 2)?;
                    blob(out, &buf)?;
                    at += n;
                    len -= n;
                }
                Ok(())
            }
        })?;
        number(out, 0)
    }
}

impl Edit {
    /// Writes the change. Reads what is only in the old file after a save:
    /// [`io::ErrorKind::FileTooLarge`] when that is too much.
    pub fn write(&self, out: &mut impl Write) -> io::Result<()> {
        match self {
            Edit::Put {
                goes_on,
                step,
                sel,
                range,
                bytes,
            } => {
                number(out, 1)?;
                number(out, u64::from(*goes_on) | u64::from(*step) << 1)?;
                select(out, *sel)?;
                number(out, range.start)?;
                number(out, range.end - range.start)?;
                blob(out, bytes)
            }
            Edit::Undo(sel) => {
                number(out, 2)?;
                select(out, *sel)
            }
            Edit::Redo(sel) => {
                number(out, 3)?;
                select(out, *sel)
            }
            Edit::All(all) => {
                number(out, 4)?;
                all.write(out)
            }
            Edit::Encoding(encoding) => {
                number(out, 5)?;
                write_encoding(out, *encoding)
            }
            Edit::Saving { count, stamp } => {
                number(out, 6)?;
                number(out, *count)?;
                write_stamp(out, *stamp)
            }
        }
    }
}

impl HugeDoc {
    pub(super) fn tree_edit(&self, tree: SumTree<Piece>, step: bool) -> Edit {
        Edit::All(Box::new(All {
            step,
            sel: self.sel,
            to: Snapshot {
                tree,
                ..self.snap.clone()
            },
            base: self.base.tree.clone(),
        }))
    }

    /// Which file the changes are of: another number after each save.
    pub fn base_id(&self) -> u64 {
        self.base.id
    }

    /// The changes since the last time, in their order.
    pub fn take_edits(&mut self) -> Vec<Edit> {
        std::mem::take(&mut self.log.edits)
    }

    /// The changes so far are not kept: what is kept next has to begin with
    /// a [`HugeDoc::checkpoint`].
    pub fn forget_edits(&mut self) {
        self.log = Log::default();
    }

    /// Makes all that is unsaved now the first change that is taken next.
    pub fn checkpoint(&mut self) {
        self.log = Log::default();
        if !self.is_dirty() {
            return;
        }
        let edit = self.tree_edit(self.snap.tree.clone(), true);
        self.log.edits.push(edit);
        // the step before it leads to the file as it is
        self.log.undo.push(self.saved_state.unwrap_or(u64::MAX));
    }

    /// The file that the changes are of. None when it is not known how it
    /// was.
    pub fn head(&self) -> Option<Head> {
        let stamp = self.base.stamp?;
        let base = Snapshot {
            tree: self
                .base
                .tree
                .clone()
                .unwrap_or_else(|| whole(self.snap.source.len)),
            ..self.snap.clone()
        };
        let len = base.len();
        Some(Head {
            path: self.path.clone(),
            stamp: (nanos(stamp.0), stamp.1),
            encoding: self.encoding(),
            eol: self.eol,
            samples: [
                base.read(0..SAMPLE.min(len)),
                base.read(len.saturating_sub(SAMPLE)..len),
            ],
        })
    }
}

// ----- reading ----------------------------------------------------------------

/// Reads from the front; none once it is cut short.
struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let (a, b) = self.0.split_at_checked(n)?;
        self.0 = b;
        Some(a)
    }

    fn number(&mut self) -> Option<u64> {
        let mut n = 0;
        for shift in (0..64).step_by(7) {
            let b = self.take(1)?[0];
            n |= u64::from(b & 0x7F) << shift;
            if b < 0x80 {
                return Some(n);
            }
        }
        None
    }

    fn blob(&mut self) -> Option<&'a [u8]> {
        let n = self.number()?;
        self.take(usize::try_from(n).ok()?)
    }

    fn select(&mut self) -> Option<Select> {
        Some(Select {
            anchor: self.number()?,
            caret: self.number()?,
        })
    }

    fn stamp(&mut self) -> Option<(u64, u64)> {
        Some((self.number()?, self.number()?))
    }

    fn encoding(&mut self) -> Option<Encoding> {
        let (kind, page) = (self.number()?, self.number()?);
        Some(match kind {
            0 => Encoding::Ansi,
            1 => Encoding::Utf8,
            2 => Encoding::Utf8Bom,
            3 => Encoding::Utf16BeBom,
            4 => Encoding::Utf16LeBom,
            5 => Encoding::CodePage(page.try_into().ok()?),
            _ => return None,
        })
    }

    fn head(&mut self) -> Option<Head> {
        if self.take(1)? != [VERSION] {
            return None;
        }
        Some(Head {
            path: PathBuf::from(std::str::from_utf8(self.blob()?).ok()?),
            stamp: self.stamp()?,
            encoding: self.encoding()?,
            eol: match self.number()? {
                0 => Eol::Windows,
                1 => Eol::Unix,
                2 => Eol::Mac,
                _ => return None,
            },
            samples: [self.blob()?.to_vec(), self.blob()?.to_vec()],
        })
    }

    fn again(&mut self) -> Option<Again> {
        Some(match self.number()? {
            1 => {
                let flags = self.number()?;
                let sel = self.select()?;
                let start = self.number()?;
                Again::Put {
                    goes_on: flags & 1 != 0,
                    step: flags & 2 != 0,
                    sel,
                    range: start..start.checked_add(self.number()?)?,
                    bytes: self.blob()?.into(),
                }
            }
            2 => Again::Undo(self.select()?),
            3 => Again::Redo(self.select()?),
            4 => {
                let step = self.number()? != 0;
                let sel = self.select()?;
                let mut pieces = Vec::new();
                let mut last: Option<Arc<[u8]>> = None;
                loop {
                    let kind = self.number()?;
                    let (text, len, newlines) = match kind {
                        0 => break,
                        1 => {
                            let (at, len) = (self.number()?, self.number()?);
                            at.checked_add(len)?;
                            (Text::File(at), len, self.number()?.checked_sub(1))
                        }
                        2 | 3 => {
                            if kind == 2 {
                                last = Some(self.blob()?.into());
                            }
                            let bytes = last.clone()?;
                            let len = bytes.len() as u64;
                            // (counted when the encoding is known)
                            (Text::Added(bytes, 0), len, None)
                        }
                        _ => return None,
                    };
                    pieces.push(Piece {
                        text,
                        len,
                        newlines,
                    });
                }
                Again::All { step, sel, pieces }
            }
            5 => Again::Encoding(self.encoding()?),
            6 => Again::Saving(self.number()?, self.stamp()?),
            _ => return None,
        })
    }
}

/// An [`Edit`] as it was read.
enum Again {
    Put {
        goes_on: bool,
        step: bool,
        sel: Select,
        range: Range<u64>,
        bytes: Arc<[u8]>,
    },
    Undo(Select),
    Redo(Select),
    All {
        step: bool,
        sel: Select,
        pieces: Vec<Piece>,
    },
    Encoding(Encoding),
    Saving(u64, (u64, u64)),
}

/// What was kept of a document.
pub struct Kept {
    pub head: Head,
    edits: Vec<Again>,
    /// Nothing was cut short.
    whole: bool,
}

/// What became of the changes that were kept.
// (there is one at a time)
#[allow(clippy::large_enum_variant)]
pub enum Recovered {
    /// The document with its changes. `count`: how many changes were kept,
    /// when more of them can be added to the same; else they have to be kept
    /// anew. `whole`: none of them was cut short.
    Document {
        doc: HugeDoc,
        count: Option<u64>,
        whole: bool,
    },
    /// The file has all of it.
    Saved,
    /// The file cannot be read now.
    Missing(io::Error),
    /// Another program changed the file, and the places the changes were
    /// made at are not known any more. The text that was put in, if it is
    /// not too much.
    Changed(Option<String>),
}

impl Kept {
    /// None when not even the file is known.
    pub fn read(bytes: &[u8]) -> Option<Kept> {
        let mut r = Reader(bytes);
        let head = r.head()?;
        let mut edits = Vec::new();
        let mut whole = true;
        while whole && !r.0.is_empty() {
            match r.again() {
                Some(e) => edits.push(e),
                None => whole = false,
            }
        }
        Some(Kept { head, edits, whole })
    }

    /// Opens the file and makes the changes again.
    pub fn recover(self) -> Recovered {
        let Kept { head, edits, whole } = self;
        let source = match Source::open(&head.path) {
            Ok(s) => s,
            Err(e) => return Recovered::Missing(e),
        };
        let now = source.stamp().map(|(time, len)| (nanos(time), len));
        let is_same = now == Some(head.stamp);
        let has_grown = || {
            let len = head.stamp.1;
            let reads = |at: u64, sample: &[u8]| {
                let mut there = vec![0; sample.len()];
                source.read_exact(at, &mut there).is_ok() && there == sample
            };
            let [first, last] = &head.samples;
            source.len > len
                && reads(0, first)
                && (len.checked_sub(last.len() as u64)).is_some_and(|at| reads(at, last))
        };
        // the file was saved, and the crash came right after that
        let saved = (edits.iter().rev())
            .find_map(|e| match e {
                Again::Saving(count, stamp) if now == Some(*stamp) => Some(*count),
                _ => None,
            })
            .filter(|_| !is_same);
        let has_grown = !is_same && saved.is_none() && has_grown();

        let len = source.len;
        let codec = Codec {
            encoding: head.encoding,
            newline: if head.eol == Eol::Mac { b'\r' } else { b'\n' },
        };
        let mut doc = HugeDoc::uncounted(source, Index::new(len), codec, head.eol, &head.path);
        doc.snap.tree = super::whole(head.stamp.1);
        let mut marks = Vec::new();
        let mut count = 0;
        let mut base = None;
        let mut valid = true;
        for edit in edits {
            if saved == Some(count) && base.is_none() {
                base = Some(doc.snap.tree.clone());
            }
            if matches!(edit, Again::Saving(..)) {
                continue;
            }
            if !doc.again(edit, head.stamp.1, &mut marks) {
                valid = false;
                break;
            }
            count += 1;
        }
        let whole = whole && valid;
        doc.forget_unless(whole && is_same);
        if let Some(saved) = saved {
            if saved >= count {
                return Recovered::Saved;
            }
        } else if !doc.is_dirty() {
            return Recovered::Saved;
        }
        if let Some(base) = base {
            let mut pieces = Vec::new();
            let moved = rebase(&doc.snap.tree, Some(&base), |part| {
                pieces.push(match part {
                    Part::Base(at, len, newlines) => Piece {
                        text: Text::File(at),
                        len,
                        newlines,
                    },
                    Part::Text(bytes, o, len) => Piece {
                        newlines: Some(codec.count_newlines(&bytes[o..o + len as usize])),
                        text: Text::Added(bytes.clone(), o),
                        len,
                    },
                    Part::Old(..) => return Err(io::ErrorKind::NotFound.into()),
                });
                Ok(())
            });
            if moved.is_err() {
                return Recovered::Changed(doc.inserted());
            }
            doc.only(SumTree::from_iter(pieces, ()));
        } else if has_grown {
            let mut tree = doc.snap.tree.clone();
            tree.push(
                Piece {
                    text: Text::File(head.stamp.1),
                    len: len - head.stamp.1,
                    newlines: None,
                },
                (),
            );
            doc.only(tree);
        } else if !is_same {
            return Recovered::Changed(doc.inserted());
        }
        for p in doc.snap.tree.iter().filter(|p| p.newlines.is_none()) {
            if let Text::File(o) = p.text {
                marks.extend([o, o + p.len]);
            }
        }
        doc.snap.index = Arc::new(Index::marked(len, marks));
        doc.count();
        let end = doc.snap.len();
        doc.sel = Select {
            anchor: doc.sel.anchor.min(end),
            caret: doc.sel.caret.min(end),
        };
        Recovered::Document {
            doc,
            count: (whole && is_same).then_some(count),
            whole,
        }
    }
}

impl HugeDoc {
    /// Makes a change again. The file is not read for it. `marks` gets the
    /// places of the file where pieces begin and end now. False for one that
    /// cannot be: something is damaged.
    fn again(&mut self, edit: Again, base: u64, marks: &mut Vec<u64>) -> bool {
        match edit {
            Again::Put {
                goes_on,
                step,
                sel,
                range,
                bytes,
            } => {
                if range.end > self.snap.len() {
                    return false;
                }
                for at in [range.start, range.end] {
                    let mut c = self.snap.tree.cursor::<Sum>(());
                    c.seek(&At(at), Bias::Right);
                    if let Some(Piece {
                        text: Text::File(o),
                        ..
                    }) = c.item()
                    {
                        marks.push(o + at - c.start().len);
                    }
                }
                self.sel = sel;
                self.put(range, bytes, goes_on, step);
            }
            Again::Undo(sel) | Again::Redo(sel) => {
                self.sel = sel;
                if !self.step(matches!(edit, Again::Undo(_))) {
                    return false;
                }
            }
            Again::All {
                step,
                sel,
                mut pieces,
            } => {
                for p in &mut pieces {
                    match &p.text {
                        Text::File(o) if o + p.len > base => return false,
                        Text::File(o) if p.newlines.is_none() => marks.extend([*o, o + p.len]),
                        Text::File(_) => {}
                        Text::Added(b, _) => {
                            p.newlines = Some(self.snap.codec.count_newlines(b));
                        }
                    }
                }
                pieces.retain(|p| p.len > 0);
                self.sel = sel;
                self.change(SumTree::from_iter(pieces, ()), step);
            }
            Again::Encoding(encoding) => {
                self.set_encoding(encoding);
            }
            Again::Saving(..) => {}
        }
        // they are kept already
        self.log.edits.clear();
        true
    }

    fn forget_unless(&mut self, goes_on: bool) {
        if !goes_on {
            self.forget_edits();
        }
    }

    /// `tree` is the unsaved text, and nothing leads back from it.
    fn only(&mut self, tree: SumTree<Piece>) {
        self.snap.tree = tree;
        self.undo.clear();
        self.redo.clear();
        self.saved_state = None;
    }

    /// The text that was put in, and where.
    fn inserted(&self) -> Option<String> {
        let mut out = String::new();
        let (mut at, mut n) = (0, 0);
        let mut goes_on = false;
        for p in self.snap.tree.iter() {
            if let Text::Added(b, o) = &p.text {
                n += 1;
                if n > MAX_INSERTED.0 || out.len() + p.len as usize > MAX_INSERTED.1 {
                    return None;
                }
                if !goes_on {
                    if !out.is_empty() {
                        out.push_str("\n\n");
                    }
                    out.push_str(&format!("[byte {at}]\n"));
                }
                out.push_str(&self.snap.codec.decode(&b[*o..o + p.len as usize]));
            }
            goes_on = matches!(p.text, Text::Added(..));
            at += p.len;
        }
        (n > 0).then_some(out)
    }
}

#[cfg(test)]
mod tests;
