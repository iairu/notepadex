//! Files too large to load: a document that stays on the disk.
//!
//! A [`HugeDoc`] opens a file of any size at once, because it reads only
//! what is asked for. Its parts:
//!
//! * [`Source`]: the open file, read in place, a range at a time. It is
//!   not mapped into memory: a log that another program truncates would
//!   then crash the editor.
//! * [`Index`]: the number of line breaks before every 256 KB of the file,
//!   counted on a background thread. It turns lines into offsets and back
//!   with one short read; until it gets to a place, line numbers there are
//!   unknown, but the text can be read all the same.
//! * A piece table in a [`SumTree`]: the document is a list of ranges of
//!   the file and pieces of typed text. An edit replaces a few pieces, and
//!   an old tree is an undo step (trees share their nodes).
//! * [`Query`]: find, count and replace over the bytes, read in chunks, on
//!   whichever thread the caller likes.
//! * [`Edit`]: each change as bytes to be kept somewhere, from which the
//!   document is made again after a crash ([`Kept`]).
//!
//! Positions are byte offsets. The text is shown in rows
//! ([`Snapshot::row_start`], [`Snapshot::row_end`]): a row is a line, or a
//! part of a line longer than [`SEGMENT`], so that a file that is one line
//! of a gigabyte scrolls like any other.

mod edits;

pub use edits::{Edit, Head, Kept, Recovered};

use crate::encoding::{ansi_code_page, decode, decode_code_page, encode, encode_code_page};
use crate::{is_word_char, Encoding, Eol};
use std::cmp::Ordering as Cmp;
use std::fs::File;
use std::io::{self, Write};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, RwLock};
use std::time::SystemTime;
use sum_tree::{Bias, ContextLessSummary, Item, SumTree};

/// Lines longer than this are shown in several rows (bytes).
pub const SEGMENT: u64 = 8192;
/// The index has a count for every block of this many bytes.
const BLOCK: u64 = 256 * 1024;
/// How much is read at a time to index, search and save.
const CHUNK: u64 = 4 * 1024 * 1024;
/// The longest match a regular expression finds across two chunks.
const OVERLAP: u64 = 64 * 1024;
/// Typed text is gathered into one piece up to this size.
const MERGE: usize = 4096;
/// Undo steps kept.
const MAX_UNDO: usize = 10_000;

// ----- the file ---------------------------------------------------------------

/// A file's modification time and size.
pub type Stamp = (SystemTime, u64);

/// The file on the disk, as long as it was when opened.
pub struct Source {
    file: File,
    len: u64,
    modified: Option<SystemTime>,
}

impl Source {
    fn open(path: &Path) -> io::Result<Source> {
        let file = File::open(path)?;
        let meta = file.metadata()?;
        if !meta.is_file() {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "not a file"));
        }
        Ok(Source {
            len: meta.len(),
            modified: meta.modified().ok(),
            file,
        })
    }

    /// Fills `buf` from `offset`. Bytes that are no longer in the file
    /// (another program truncated it) read as zeros.
    fn read(&self, offset: u64, buf: &mut [u8]) {
        let mut done = 0;
        while done < buf.len() {
            match read_at(&self.file, &mut buf[done..], offset + done as u64) {
                Ok(0) => break,
                Ok(n) => done += n,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                Err(_) => break,
            }
        }
        buf[done..].fill(0);
    }

    /// As [`Source::read`], but an error for what cannot be read: a save
    /// must not write zeros in its place.
    fn read_exact(&self, offset: u64, buf: &mut [u8]) -> io::Result<()> {
        let mut done = 0;
        while done < buf.len() {
            match read_at(&self.file, &mut buf[done..], offset + done as u64) {
                Ok(0) => {
                    return Err(io::Error::new(
                        io::ErrorKind::UnexpectedEof,
                        "another program shortened the file since it was opened",
                    ))
                }
                Ok(n) => done += n,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                Err(e) => return Err(e),
            }
        }
        Ok(())
    }

    fn stamp(&self) -> Option<Stamp> {
        Some((self.modified?, self.len))
    }

    /// Whether another program wrote over the file since it was opened.
    /// Text added at the end does not count: what was there is still there.
    fn overwritten(&self) -> bool {
        match self.file.metadata() {
            Ok(m) => {
                m.len() < self.len || (m.len() == self.len && m.modified().ok() != self.modified)
            }
            Err(_) => true,
        }
    }
}

#[cfg(unix)]
fn read_at(file: &File, buf: &mut [u8], offset: u64) -> io::Result<usize> {
    std::os::unix::fs::FileExt::read_at(file, buf, offset)
}

#[cfg(windows)]
fn read_at(file: &File, buf: &mut [u8], offset: u64) -> io::Result<usize> {
    std::os::windows::fs::FileExt::seek_read(file, buf, offset)
}

#[cfg(not(any(unix, windows)))]
fn read_at(_: &File, _: &mut [u8], _: u64) -> io::Result<usize> {
    Err(io::ErrorKind::Unsupported.into())
}

// ----- characters and line breaks ------------------------------------------------

/// How the bytes of a document are read: its encoding, and the unit that
/// ends a line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Codec {
    pub encoding: Encoding,
    /// `\n`, or `\r` in a classic Mac file.
    pub newline: u8,
}

impl Codec {
    /// Bytes of a code unit.
    pub fn unit(self) -> u64 {
        match self.encoding {
            Encoding::Utf16LeBom | Encoding::Utf16BeBom => 2,
            _ => 1,
        }
    }

    fn bom(self) -> &'static [u8] {
        match self.encoding {
            Encoding::Utf8Bom => &[0xEF, 0xBB, 0xBF],
            Encoding::Utf16LeBom => &[0xFF, 0xFE],
            Encoding::Utf16BeBom => &[0xFE, 0xFF],
            _ => &[],
        }
    }

    fn is_utf8(self) -> bool {
        matches!(self.encoding, Encoding::Utf8 | Encoding::Utf8Bom)
    }

    fn code_page(self) -> u16 {
        match self.encoding {
            Encoding::CodePage(cp) => cp,
            _ => ansi_code_page(),
        }
    }

    /// The two bytes of the code unit of ASCII character `c` in UTF-16.
    fn wide(self, c: u8) -> [u8; 2] {
        if self.encoding == Encoding::Utf16LeBom {
            [c, 0]
        } else {
            [0, c]
        }
    }

    fn is_unit(self, bytes: &[u8], c: u8) -> bool {
        if self.unit() == 1 {
            bytes.first() == Some(&c)
        } else {
            bytes.get(..2) == Some(&self.wide(c)[..])
        }
    }

    fn count_newlines(self, bytes: &[u8]) -> u64 {
        if self.unit() == 1 {
            memchr::memchr_iter(self.newline, bytes).count() as u64
        } else {
            let nl = self.wide(self.newline);
            bytes
                .as_chunks::<2>()
                .0
                .iter()
                .filter(|u| **u == nl)
                .count() as u64
        }
    }

    /// Where the first line break in `bytes` begins.
    pub fn find_newline(self, bytes: &[u8]) -> Option<usize> {
        if self.unit() == 1 {
            memchr::memchr(self.newline, bytes)
        } else {
            let nl = self.wide(self.newline);
            bytes
                .as_chunks::<2>()
                .0
                .iter()
                .position(|u| *u == nl)
                .map(|i| i * 2)
        }
    }

    fn rfind_newline(self, bytes: &[u8]) -> Option<usize> {
        if self.unit() == 1 {
            memchr::memrchr(self.newline, bytes)
        } else {
            let nl = self.wide(self.newline);
            bytes
                .as_chunks::<2>()
                .0
                .iter()
                .rposition(|u| *u == nl)
                .map(|i| i * 2)
        }
    }

    /// The offset in `bytes` just after line break number `n` (from 1).
    fn after_newline(self, bytes: &[u8], n: u64) -> Option<usize> {
        let i = n.checked_sub(1)? as usize;
        if self.unit() == 1 {
            memchr::memchr_iter(self.newline, bytes)
                .nth(i)
                .map(|p| p + 1)
        } else {
            let nl = self.wide(self.newline);
            bytes
                .as_chunks::<2>()
                .0
                .iter()
                .enumerate()
                .filter(|(_, u)| **u == nl)
                .nth(i)
                .map(|(p, _)| p * 2 + 2)
        }
    }

    /// The character at the start of `bytes` and its length. What is not
    /// valid in the encoding is one U+FFFD a byte (or code unit).
    fn first_char(self, bytes: &[u8]) -> (char, usize) {
        const BAD: char = char::REPLACEMENT_CHARACTER;
        let Some(&b) = bytes.first() else {
            return (BAD, 1);
        };
        if self.unit() == 2 {
            let unit = |i: usize| {
                let u = [*bytes.get(i)?, *bytes.get(i + 1)?];
                Some(if self.encoding == Encoding::Utf16LeBom {
                    u16::from_le_bytes(u)
                } else {
                    u16::from_be_bytes(u)
                })
            };
            let Some(a) = unit(0) else { return (BAD, 1) };
            let pair = [a, unit(2).unwrap_or(0)];
            return match char::decode_utf16(pair).next() {
                Some(Ok(c)) => (c, c.len_utf16() * 2),
                _ => (BAD, 2),
            };
        }
        if b < 0x80 {
            return (b as char, 1);
        }
        if self.is_utf8() {
            let n = match b {
                0xC2..=0xDF => 2,
                0xE0..=0xEF => 3,
                0xF0..=0xF4 => 4,
                _ => return (BAD, 1),
            };
            return match bytes.get(..n).and_then(|s| std::str::from_utf8(s).ok()) {
                Some(s) => (s.chars().next().unwrap_or(BAD), n),
                None => (BAD, 1),
            };
        }
        // a code page: one byte, or two to four in the East Asian ones
        for n in 1..=bytes.len().min(4) {
            let text = decode_code_page(&bytes[..n], self.code_page());
            let mut chars = text.chars();
            if let (Some(c), None) = (chars.next(), chars.next()) {
                if c != BAD {
                    return (c, n);
                }
            }
        }
        (BAD, 1)
    }

    /// The characters of `bytes`, each with its offset.
    pub fn chars(self, bytes: &[u8]) -> Vec<(u32, char)> {
        let mut out = Vec::with_capacity(bytes.len() / self.unit() as usize);
        let mut i = 0;
        while i < bytes.len() {
            let (c, n) = self.first_char(&bytes[i..]);
            out.push((i as u32, c));
            i += n;
        }
        out
    }

    pub fn decode(self, bytes: &[u8]) -> String {
        if self.is_utf8() {
            String::from_utf8_lossy(bytes).into_owned()
        } else if self.unit() == 2 {
            self.chars(bytes).into_iter().map(|(_, c)| c).collect()
        } else {
            decode_code_page(bytes, self.code_page())
        }
    }

    /// `text` in the encoding, without a byte order mark.
    pub fn encode(self, text: &str) -> Vec<u8> {
        if self.is_utf8() {
            text.as_bytes().to_vec()
        } else if self.unit() == 2 {
            encode(text, self.encoding)[2..].to_vec()
        } else {
            encode_code_page(text, self.code_page())
        }
    }

    fn char_before(self, bytes: &[u8]) -> Option<char> {
        let n = bytes.len();
        if self.unit() == 2 {
            return (n >= 2).then(|| self.first_char(&bytes[n - 2..]).0);
        }
        if self.is_utf8() {
            let from = (n.saturating_sub(4)..n)
                .rev()
                .find(|&i| bytes[i] & 0xC0 != 0x80)?;
            return Some(self.first_char(&bytes[from..]).0);
        }
        bytes.last().map(|&b| self.first_char(&[b]).0)
    }
}

// ----- the index of line breaks ------------------------------------------------------

/// Line breaks before every [`BLOCK`] bytes of the file. Filled from the
/// start by a background thread.
pub struct Index {
    /// `counts[i]`: the line breaks in the first `i` blocks.
    counts: RwLock<Vec<u64>>,
    /// Bytes counted so far.
    covered: AtomicU64,
    len: u64,
    stop: AtomicBool,
    /// Offsets that will be asked for, in order: where the pieces of a
    /// document that comes back begin and end. The line breaks before each
    /// are counted on the way, instead of reading a block for each later.
    marks: Vec<u64>,
    mark_counts: RwLock<Vec<u64>>,
}

impl Index {
    fn new(len: u64) -> Index {
        Index::marked(len, Vec::new())
    }

    fn marked(len: u64, mut marks: Vec<u64>) -> Index {
        marks.sort_unstable();
        marks.dedup();
        Index {
            counts: RwLock::new(vec![0]),
            covered: AtomicU64::new(0),
            len,
            stop: AtomicBool::new(false),
            marks,
            mark_counts: Default::default(),
        }
    }

    /// The index of a file that begins as the one `old` belongs to and is
    /// now `len` bytes long.
    fn continued(old: &Index, len: u64) -> Index {
        let mut counts = read_lock(&old.counts).clone();
        // the last block may have been a part of one
        counts.truncate((old.len.min(old.covered()) / BLOCK) as usize + 1);
        let covered = (counts.len() as u64 - 1) * BLOCK;
        Index {
            counts: RwLock::new(counts),
            covered: AtomicU64::new(covered),
            len,
            stop: AtomicBool::new(false),
            marks: Vec::new(),
            mark_counts: Default::default(),
        }
    }

    pub fn covered(&self) -> u64 {
        self.covered.load(Ordering::Acquire)
    }

    pub fn done(&self) -> bool {
        self.covered() >= self.len
    }

    /// Counts what is not counted yet.
    fn fill(&self, source: &Source, codec: Codec) {
        let mut at = self.covered();
        let mut total = read_lock(&self.counts).last().copied().unwrap_or(0);
        let mut buf = vec![0u8; CHUNK as usize];
        let mut marks = &self.marks[..];
        while at < self.len && !self.stop.load(Ordering::Relaxed) {
            let n = (self.len - at).min(CHUNK) as usize;
            source.read(at, &mut buf[..n]);
            let here = marks.partition_point(|m| *m < at + n as u64);
            if here > 0 {
                let (mut from, mut sum) = (0, total);
                let counts: Vec<u64> = marks[..here]
                    .iter()
                    .map(|m| {
                        let to = (m - at) as usize;
                        sum += codec.count_newlines(&buf[from..to]);
                        from = to;
                        sum
                    })
                    .collect();
                self.mark_counts
                    .write()
                    .unwrap_or_else(|e| e.into_inner())
                    .extend(counts);
                marks = &marks[here..];
            }
            let sums: Vec<u64> = buf[..n]
                .chunks(BLOCK as usize)
                .map(|b| {
                    total += codec.count_newlines(b);
                    total
                })
                .collect();
            self.counts
                .write()
                .unwrap_or_else(|e| e.into_inner())
                .extend(sums);
            at += n as u64;
            self.covered.store(at, Ordering::Release);
        }
    }

    /// Line breaks before `offset`; `None` when not counted that far yet.
    fn before(&self, source: &Source, codec: Codec, offset: u64) -> Option<u64> {
        if offset > self.covered() {
            return None;
        }
        if let Ok(i) = self.marks.binary_search(&offset) {
            if let Some(n) = read_lock(&self.mark_counts).get(i) {
                return Some(*n);
            }
        }
        let block = offset / BLOCK;
        let base = *read_lock(&self.counts).get(block as usize)?;
        let mut buf = vec![0u8; (offset - block * BLOCK) as usize];
        source.read(block * BLOCK, &mut buf);
        Some(base + codec.count_newlines(&buf))
    }

    /// The offset just after line break number `n` (from 1) of the file.
    fn after(&self, source: &Source, codec: Codec, n: u64) -> Option<u64> {
        let (block, base) = {
            let counts = read_lock(&self.counts);
            if *counts.last()? < n {
                return None;
            }
            let block = counts.partition_point(|c| *c < n).checked_sub(1)?;
            (block as u64, counts[block])
        };
        let start = block * BLOCK;
        let mut buf = vec![0u8; (self.len - start).min(BLOCK) as usize];
        source.read(start, &mut buf);
        Some(start + codec.after_newline(&buf, n - base)? as u64)
    }
}

fn read_lock<T>(lock: &RwLock<T>) -> std::sync::RwLockReadGuard<'_, T> {
    lock.read().unwrap_or_else(|e| e.into_inner())
}

// ----- pieces --------------------------------------------------------------------------

#[derive(Clone)]
enum Text {
    /// From this offset of the file.
    File(u64),
    /// Typed or pasted, from this offset of the buffer.
    Added(Arc<[u8]>, usize),
}

#[derive(Clone)]
struct Piece {
    text: Text,
    len: u64,
    /// Its line breaks; `None` while the index has not got there.
    newlines: Option<u64>,
}

#[derive(Clone, Debug, Default)]
struct Sum {
    len: u64,
    newlines: u64,
    /// Pieces whose line breaks are not counted yet.
    unknown: u64,
}

impl Item for Piece {
    type Summary = Sum;

    fn summary(&self, _: ()) -> Sum {
        Sum {
            len: self.len,
            newlines: self.newlines.unwrap_or(0),
            unknown: self.newlines.is_none() as u64,
        }
    }
}

impl ContextLessSummary for Sum {
    fn zero() -> Self {
        Sum::default()
    }

    fn add_summary(&mut self, s: &Self) {
        self.len += s.len;
        self.newlines += s.newlines;
        self.unknown += s.unknown;
    }
}

/// Seeks by bytes.
struct At(u64);
/// Seeks to the piece with this line break.
struct Break(u64);

impl<'a> sum_tree::SeekTarget<'a, Sum, Sum> for At {
    fn cmp(&self, at: &Sum, _: ()) -> Cmp {
        self.0.cmp(&at.len)
    }
}

impl<'a> sum_tree::SeekTarget<'a, Sum, Sum> for Break {
    fn cmp(&self, at: &Sum, _: ()) -> Cmp {
        self.0.cmp(&at.newlines)
    }
}

// ----- a state of the document ------------------------------------------------------------

/// The document at one moment. Cheap to copy and to send to another
/// thread; edits do not change it.
#[derive(Clone)]
pub struct Snapshot {
    source: Arc<Source>,
    index: Arc<Index>,
    tree: SumTree<Piece>,
    codec: Codec,
}

/// Told how far a search or a save is, and whether to give up.
#[derive(Default)]
pub struct Progress {
    done: AtomicU64,
    total: AtomicU64,
    cancelled: AtomicBool,
}

impl Progress {
    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::Relaxed);
    }

    pub fn cancelled(&self) -> bool {
        self.cancelled.load(Ordering::Relaxed)
    }

    /// From 0 to 1.
    pub fn fraction(&self) -> f32 {
        let total = self.total.load(Ordering::Relaxed).max(1);
        (self.done.load(Ordering::Relaxed) as f64 / total as f64).min(1.0) as f32
    }

    fn start(&self, total: u64) {
        self.done.store(0, Ordering::Relaxed);
        self.total.store(total, Ordering::Relaxed);
    }

    fn add(&self, n: u64) {
        self.done.fetch_add(n, Ordering::Relaxed);
    }
}

fn cancelled() -> io::Error {
    io::Error::new(io::ErrorKind::Interrupted, "cancelled")
}

impl Snapshot {
    pub fn len(&self) -> u64 {
        self.tree.summary().len
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn codec(&self) -> Codec {
        self.codec
    }

    /// Where the text begins: after the byte order mark.
    pub fn start(&self) -> u64 {
        (self.codec.bom().len() as u64).min(self.len())
    }

    /// How much of the file has its lines counted, from 0 to 1.
    pub fn counted(&self) -> f32 {
        if self.index.done() {
            1.0
        } else {
            (self.index.covered() as f64 / self.index.len.max(1) as f64) as f32
        }
    }

    fn each_piece(
        &self,
        range: Range<u64>,
        mut f: impl FnMut(&Piece, Range<u64>) -> io::Result<()>,
    ) -> io::Result<()> {
        let mut c = self.tree.cursor::<Sum>(());
        c.seek(&At(range.start), Bias::Right);
        while let Some(p) = c.item() {
            let at = c.start().len;
            if at >= range.end {
                break;
            }
            let a = range.start.max(at) - at;
            let b = (range.end - at).min(p.len);
            f(p, a..b)?;
            c.next();
        }
        Ok(())
    }

    /// The bytes of `range` (cut at the end of the document).
    pub fn read(&self, range: Range<u64>) -> Vec<u8> {
        let mut out = Vec::new();
        self.read_into(range, &mut out);
        out
    }

    fn read_into(&self, range: Range<u64>, out: &mut Vec<u8>) {
        out.clear();
        let end = range.end.min(self.len());
        if range.start >= end {
            return;
        }
        out.reserve((end - range.start) as usize);
        let _ = self.each_piece(range.start..end, |p, r| {
            match &p.text {
                Text::File(o) => {
                    let at = out.len();
                    out.resize(at + (r.end - r.start) as usize, 0);
                    self.source.read(o + r.start, &mut out[at..]);
                }
                Text::Added(b, o) => {
                    out.extend_from_slice(&b[o + r.start as usize..o + r.end as usize])
                }
            }
            Ok(())
        });
    }

    pub fn text(&self, range: Range<u64>) -> String {
        self.codec.decode(&self.read(range))
    }

    // ----- lines -----

    fn newlines_in(&self, text: &Text, range: Range<u64>) -> Option<u64> {
        match text {
            Text::File(o) => {
                let a = self
                    .index
                    .before(&self.source, self.codec, o + range.start)?;
                let b = self.index.before(&self.source, self.codec, o + range.end)?;
                Some(b - a)
            }
            Text::Added(b, o) => Some(
                self.codec
                    .count_newlines(&b[o + range.start as usize..o + range.end as usize]),
            ),
        }
    }

    /// Lines of the document; `None` while they are being counted.
    pub fn lines(&self) -> Option<u64> {
        let s = self.tree.summary();
        (s.unknown == 0).then_some(s.newlines + 1)
    }

    /// Lines counted so far, or guessed from them for the whole document.
    pub fn lines_estimate(&self) -> u64 {
        self.lines().unwrap_or_else(|| {
            let n = read_lock(&self.index.counts).last().copied().unwrap_or(0);
            let part = self.index.covered().max(1) as f64 / self.index.len.max(1) as f64;
            (n as f64 / part) as u64 + 1
        })
    }

    /// The line (from 0) that `offset` is in, if counted that far.
    pub fn line_of(&self, offset: u64) -> Option<u64> {
        let offset = offset.min(self.len());
        let mut c = self.tree.cursor::<Sum>(());
        c.seek(&At(offset), Bias::Right);
        let before = c.start().clone();
        if before.unknown > 0 {
            return None;
        }
        match c.item() {
            Some(p) if offset > before.len => {
                Some(before.newlines + self.newlines_in(&p.text, 0..offset - before.len)?)
            }
            _ => Some(before.newlines),
        }
    }

    /// Where `line` (from 0) begins: the end of the document for a line
    /// past the last, `None` when not counted that far.
    pub fn line_start(&self, line: u64) -> Option<u64> {
        if line == 0 {
            return Some(self.start());
        }
        let total = self.tree.summary();
        if total.unknown == 0 && line > total.newlines {
            return Some(self.len());
        }
        let mut c = self.tree.cursor::<Sum>(());
        if total.unknown == 0 {
            c.seek(&Break(line), Bias::Left);
        } else {
            // the first pieces are counted, or are being counted
            c.next();
            while let Some(p) = c.item() {
                match p.newlines {
                    Some(n) if c.start().newlines + n < line => c.next(),
                    _ => break,
                }
            }
        }
        let (at, n) = (c.start().len, line - c.start().newlines);
        let p = c.item()?;
        match &p.text {
            Text::File(o) => {
                let base = self.index.before(&self.source, self.codec, *o)?;
                let to = self.index.after(&self.source, self.codec, base + n)?;
                (to <= o + p.len).then(|| at + to - o)
            }
            Text::Added(b, o) => {
                let bytes = &b[*o..o + p.len as usize];
                Some(at + self.codec.after_newline(bytes, n)? as u64)
            }
        }
    }

    // ----- rows -----

    /// A long line breaks at the multiples of [`SEGMENT`] that have no line
    /// break in the [`SEGMENT`] bytes before them. That can be told from
    /// the text around the place, wherever it is in the file.
    fn segment_break(&self, at: u64) -> Option<u64> {
        if at < SEGMENT + self.start() || at >= self.len() {
            return None;
        }
        let bytes = self.read(at - SEGMENT..at + 4);
        let (before, after) = bytes.split_at(SEGMENT as usize);
        if self.codec.find_newline(before).is_some() {
            return None;
        }
        // not inside a character, and not in front of the line break
        let mut skip = 0;
        if self.codec.is_utf8() {
            skip = after
                .iter()
                .take(3)
                .take_while(|b| **b & 0xC0 == 0x80)
                .count();
        } else if self.codec.unit() == 2 && after.len() >= 2 {
            let high = after[(self.codec.encoding == Encoding::Utf16LeBom) as usize];
            if (0xDC..0xE0).contains(&high) {
                skip = 2;
            }
        }
        let rest = &after[skip..];
        let nl = self.codec.newline;
        if self.codec.is_unit(rest, nl)
            || (self.codec.is_unit(rest, b'\r')
                && self
                    .codec
                    .is_unit(rest.get(self.codec.unit() as usize..)?, nl))
        {
            return None;
        }
        Some(at + skip as u64)
    }

    /// The start of the row that `offset` is in.
    pub fn row_start(&self, offset: u64) -> u64 {
        let offset = offset.min(self.len());
        let first = self.start();
        if offset <= first {
            return first;
        }
        let at = offset / SEGMENT * SEGMENT;
        let mut best = first;
        // most lines are short: look near first
        let mut to = offset;
        for size in [512, 4096, SEGMENT * 3] {
            let from = (offset.saturating_sub(size) / 2 * 2).max(first);
            if from < to {
                if let Some(p) = self.codec.rfind_newline(&self.read(from..to)) {
                    best = from + p as u64 + self.codec.unit();
                    break;
                }
                to = from;
                best = from;
            }
        }
        for m in [
            at,
            at.saturating_sub(SEGMENT),
            at.saturating_sub(2 * SEGMENT),
        ] {
            if m <= best {
                break;
            }
            if let Some(b) = self.segment_break(m) {
                if b <= offset {
                    return b.max(best);
                }
            }
        }
        best
    }

    /// The end of the text of the row that begins at `start`, and where the
    /// next row begins (`None` after the last row).
    pub fn row_end(&self, start: u64) -> (u64, Option<u64>) {
        let len = self.len();
        let unit = self.codec.unit();
        let mut from = start;
        let mut brk = start / SEGMENT * SEGMENT + SEGMENT;
        let mut size = 512;
        loop {
            // up to the next place a long line may break at
            let to = (from + size).min(brk).min(len);
            let bytes = self.read(from..to);
            if let Some(p) = self.codec.find_newline(&bytes) {
                let end = from + p as u64;
                // CR LF
                let cr = self.codec.newline == b'\n'
                    && end >= start + unit
                    && self.codec.is_unit(&self.read(end - unit..end), b'\r');
                return (if cr { end - unit } else { end }, Some(end + unit));
            }
            if to >= len {
                return (len, None);
            }
            if to == brk {
                if let Some(b) = self.segment_break(brk).filter(|b| *b > start) {
                    return (b, Some(b));
                }
                brk += SEGMENT;
            }
            from = to;
            size = (size * 4).min(SEGMENT);
        }
    }

    /// Whether a line begins at `offset` (not the rest of a long line).
    pub fn is_line_start(&self, offset: u64) -> bool {
        offset <= self.start()
            || self.codec.is_unit(
                &self.read(offset - self.codec.unit()..offset),
                self.codec.newline,
            )
    }

    /// The position a character after `offset`; CR LF counts as one.
    pub fn next_char(&self, offset: u64) -> u64 {
        let bytes = self.read(offset..offset + 4);
        if bytes.is_empty() {
            return self.len();
        }
        let unit = self.codec.unit() as usize;
        let n = if self.codec.newline == b'\n'
            && self.codec.is_unit(&bytes, b'\r')
            && bytes.len() > unit
            && self.codec.is_unit(&bytes[unit..], b'\n')
        {
            2 * unit
        } else {
            self.codec.first_char(&bytes).1
        };
        (offset + n as u64).min(self.len())
    }

    /// The position a character before `offset`.
    pub fn prev_char(&self, offset: u64) -> u64 {
        if offset <= self.start() {
            return self.start();
        }
        let row = self.row_start(offset - 1);
        let (end, _) = self.row_end(row);
        if offset > end {
            return end;
        }
        let bytes = self.read(row..offset);
        self.codec
            .chars(&bytes)
            .last()
            .map_or(row, |(i, _)| row + *i as u64)
    }

    /// `offset` moved back to the start of the character it is in.
    pub fn snap(&self, offset: u64) -> u64 {
        let offset = offset.clamp(self.start(), self.len());
        let row = self.row_start(offset);
        let (end, _) = self.row_end(row);
        if offset >= end {
            return end;
        }
        let bytes = self.read(row..(offset + 4).min(end));
        self.codec
            .chars(&bytes)
            .iter()
            .rev()
            .map(|(i, _)| row + *i as u64)
            .find(|i| *i <= offset)
            .unwrap_or(row)
    }

    // ----- searching -----

    /// Goes through `range` in chunks. For each, `f` gets the offset of the
    /// bytes read, the bytes, the part of them this chunk stands for (the
    /// parts follow on from each other) and the matches in that part.
    fn scan(
        &self,
        query: &Query,
        range: Range<u64>,
        progress: &Progress,
        mut f: impl FnMut(u64, &[u8], Range<usize>, &[Range<usize>]) -> bool,
    ) -> io::Result<()> {
        const CONTEXT: u64 = 16;
        let len = self.len();
        let mut at = range.start;
        let mut hay = Vec::new();
        let mut found = Vec::new();
        while at < range.end {
            if progress.cancelled() {
                return Err(cancelled());
            }
            let base = at.saturating_sub(CONTEXT);
            let end = (at + CHUNK).min(range.end);
            self.read_into(base..(end + query.overlap).min(len), &mut hay);
            let part = (at - base) as usize..(end - base) as usize;
            query.matches(&hay, part.clone(), self.codec, &mut found);
            let stop = found.last().map_or(part.end, |m| m.end.max(part.end));
            let next = base + stop as u64;
            if !f(base, &hay, part.start..stop, &found) {
                return Ok(());
            }
            progress.add(next - at);
            at = next;
        }
        Ok(())
    }

    /// The first match from `from` on, or, `backward`, the last that ends
    /// at or before it; with `wrap`, going on from the other end.
    pub fn find(
        &self,
        query: &Query,
        from: u64,
        backward: bool,
        wrap: bool,
        progress: &Progress,
    ) -> io::Result<Option<Range<u64>>> {
        let (first, len) = (self.start(), self.len());
        let from = from.clamp(first, len);
        progress.start(if wrap {
            len - first
        } else if backward {
            from - first
        } else {
            len - from
        });
        if backward {
            if let Some(m) = self.find_last(query, first..from, from, progress)? {
                return Ok(Some(m));
            }
            if wrap {
                return self.find_last(query, from..len, len, progress);
            }
        } else {
            if let Some(m) = self.find_first(query, from..len, progress)? {
                return Ok(Some(m));
            }
            if wrap {
                return self.find_first(query, first..from, progress);
            }
        }
        Ok(None)
    }

    fn find_first(
        &self,
        query: &Query,
        range: Range<u64>,
        progress: &Progress,
    ) -> io::Result<Option<Range<u64>>> {
        let mut out = None;
        self.scan(query, range, progress, |base, _, _, found| {
            out = found
                .first()
                .map(|m| base + m.start as u64..base + m.end as u64);
            out.is_none()
        })?;
        Ok(out)
    }

    fn find_last(
        &self,
        query: &Query,
        range: Range<u64>,
        limit: u64,
        progress: &Progress,
    ) -> io::Result<Option<Range<u64>>> {
        let mut end = range.end;
        while end > range.start {
            let start = end.saturating_sub(CHUNK).max(range.start);
            let mut out = None;
            self.scan(query, start..end, progress, |base, _, _, found| {
                for m in found {
                    let m = base + m.start as u64..base + m.end as u64;
                    if m.start < end && m.end <= limit {
                        out = Some(m);
                    }
                }
                true
            })?;
            if out.is_some() {
                return Ok(out);
            }
            end = start;
        }
        Ok(None)
    }

    /// Tells `f` where the matches begin, a chunk of the document at a
    /// time and in order.
    pub fn find_all(
        &self,
        query: &Query,
        progress: &Progress,
        mut f: impl FnMut(&[u64]),
    ) -> io::Result<()> {
        progress.start(self.len());
        let mut starts = Vec::new();
        self.scan(
            query,
            self.start()..self.len(),
            progress,
            |base, _, _, m| {
                starts.clear();
                starts.extend(m.iter().map(|m| base + m.start as u64));
                f(&starts);
                true
            },
        )
    }

    /// The matches that touch `range`: a few rows, to be highlighted.
    pub fn matches_near(&self, query: &Query, range: Range<u64>) -> Vec<Range<u64>> {
        let from = range.start.saturating_sub(query.overlap.min(1024)) / 2 * 2;
        let mut out = Vec::new();
        let _ = self.scan(
            query,
            from.max(self.start())..range.end,
            &Progress::default(),
            |base, _, _, found| {
                out.extend(
                    found
                        .iter()
                        .map(|m| base + m.start as u64..base + m.end as u64)
                        .filter(|m| m.end > range.start),
                );
                true
            },
        );
        out
    }

    /// The document with every match in `range` replaced, and how many
    /// there were. More than `limit` is an error.
    pub fn replace_all(
        &self,
        query: &Query,
        with: &Replacement,
        range: Range<u64>,
        limit: u64,
        progress: &Progress,
    ) -> io::Result<(Replaced, u64)> {
        progress.start(range.end - range.start);
        let mut b = Builder {
            snap: self,
            pieces: Vec::new(),
        };
        let mut count = 0u64;
        // how far the pieces made so far reach in this document
        let mut reached = range.start;
        let mut too_many = false;
        b.keep_counted(0..range.start);
        self.scan(query, range.clone(), progress, |base, hay, part, found| {
            let mut at = part.start;
            for m in found {
                if base + m.end as u64 > range.end {
                    break;
                }
                b.keep(base, hay, at..m.start);
                b.add(with.bytes(query, hay, m.start));
                at = m.end;
                count += 1;
            }
            b.keep(base, hay, at..part.end);
            reached = base + part.end as u64;
            too_many = count > limit;
            !too_many
        })?;
        if too_many {
            return Err(io::Error::other(format!(
                "there are more than {limit} matches, too many to replace at once"
            )));
        }
        b.keep_counted(reached..self.len());
        Ok((Replaced(SumTree::from_iter(b.pieces, ())), count))
    }

    // ----- saving -----

    /// Writes the document to `path`: into a new file next to it, which
    /// then takes its place, so that the file is whole at every moment.
    pub fn save(&self, path: &Path, progress: &Progress) -> io::Result<Saved> {
        self.save_telling(path, progress, |_| {})
    }

    /// As [`Snapshot::save`]. `ready` gets the stamp that the new file has,
    /// right before that takes the place of the old one.
    pub fn save_telling(
        &self,
        path: &Path,
        progress: &Progress,
        ready: impl FnOnce(Stamp),
    ) -> io::Result<Saved> {
        progress.start(self.len());
        if self.source.overwritten() {
            return Err(io::Error::other(
                "another program changed the file since it was opened, and the parts of it that \
                 are not in memory are gone. Reload it.",
            ));
        }
        // a link stays a link
        let path = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
        let name = path
            .file_name()
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "no file name"))?;
        let mut temp_name = std::ffi::OsString::from(".");
        temp_name.push(name);
        temp_name.push(format!(".{}", std::process::id()));
        // (one that is not whole has another name: what a crash leaves of it
        // is removed, see `safe_write::clean_up`)
        let mut part = temp_name.clone();
        part.push(crate::safe_write::PART);
        temp_name.push(".nex-save");
        let (part, temp) = (path.with_file_name(part), path.with_file_name(temp_name));
        let written = self.write_file(&part, progress).and_then(|()| {
            std::fs::rename(&part, &temp)?;
            if let Ok(meta) = std::fs::metadata(&path) {
                std::fs::set_permissions(&temp, meta.permissions())?;
                #[cfg(unix)]
                {
                    use std::os::unix::fs::MetadataExt;
                    // only root may, and then it matters
                    let _ = std::os::unix::fs::chown(&temp, Some(meta.uid()), Some(meta.gid()));
                }
            }
            Ok(())
        });
        if let Err(e) = written {
            let _ = std::fs::remove_file(&part);
            let _ = std::fs::remove_file(&temp);
            return Err(e);
        }
        if let Some(stamp) = stamp_of(&temp) {
            ready(stamp);
        }
        match crate::safe_write::rename(&temp, &path) {
            Ok(()) => Ok(Saved::Done),
            // (it has its name when only flushing that failed)
            Err(e) if temp.exists() && path.exists() => {
                log_rename(&e);
                Ok(Saved::Waiting(temp))
            }
            Err(e) => {
                let _ = std::fs::remove_file(&temp);
                Err(e)
            }
        }
    }

    fn write_file(&self, to: &Path, progress: &Progress) -> io::Result<()> {
        let mut file = File::create(to)?;
        let mut buf = Vec::new();
        // small pieces (after Replace All) are gathered
        let mut out = io::BufWriter::with_capacity(1 << 20, &mut file);
        self.each_piece(0..self.len(), |p, _| {
            match &p.text {
                Text::Added(b, o) => out.write_all(&b[*o..*o + p.len as usize])?,
                Text::File(o) => {
                    let mut at = 0;
                    while at < p.len {
                        if progress.cancelled() {
                            return Err(cancelled());
                        }
                        let n = (p.len - at).min(CHUNK);
                        buf.resize(n as usize, 0);
                        self.source.read_exact(o + at, &mut buf)?;
                        out.write_all(&buf)?;
                        at += n;
                        progress.add(n);
                    }
                }
            }
            Ok(())
        })?;
        out.flush()?;
        drop(out);
        file.sync_all()
    }
}

fn stamp_of(path: &Path) -> Option<Stamp> {
    let meta = std::fs::metadata(path).ok()?;
    Some((meta.modified().ok()?, meta.len()))
}

/// The file could not be replaced while it is open; nothing is lost.
fn log_rename(e: &io::Error) {
    if cfg!(debug_assertions) {
        eprintln!("huge file: {e}, closing it to replace it");
    }
}

/// What became of a save.
#[derive(Debug, PartialEq)]
pub enum Saved {
    Done,
    /// Written in full to this file, which could not take the place of the
    /// document's while that is open (some drives on Windows): see
    /// [`HugeDoc::move_to`].
    Waiting(PathBuf),
}

/// A document's pieces after [`Snapshot::replace_all`].
pub struct Replaced(SumTree<Piece>);

/// Puts together the pieces of a new document.
struct Builder<'a> {
    snap: &'a Snapshot,
    pieces: Vec<Piece>,
}

impl Builder<'_> {
    fn push(&mut self, piece: Piece) {
        if piece.len == 0 {
            return;
        }
        // what follows on in the file is one piece
        if let (Some(last), Text::File(o)) = (self.pieces.last_mut(), &piece.text) {
            if matches!(last.text, Text::File(p) if p + last.len == *o) {
                last.len += piece.len;
                last.newlines = last.newlines.zip(piece.newlines).map(|(a, b)| a + b);
                return;
            }
        }
        self.pieces.push(piece);
    }

    fn add(&mut self, bytes: Arc<[u8]>) {
        self.push(Piece {
            len: bytes.len() as u64,
            newlines: Some(self.snap.codec.count_newlines(&bytes)),
            text: Text::Added(bytes, 0),
        });
    }

    /// Keeps `part` of the bytes `hay` read from `base`.
    fn keep(&mut self, base: u64, hay: &[u8], part: Range<usize>) {
        let range = base + part.start as u64..base + part.end as u64;
        let mut at = part.start;
        let snap = self.snap;
        let _ = snap.each_piece(range, |p, r| {
            let n = (r.end - r.start) as usize;
            let newlines = snap.codec.count_newlines(&hay[at..at + n]);
            at += n;
            self.push(p.part(r, Some(newlines)));
            Ok(())
        });
    }

    /// Keeps `range`, with the line breaks as the index counts them.
    fn keep_counted(&mut self, range: Range<u64>) {
        let snap = self.snap;
        let _ = snap.each_piece(range, |p, r| {
            let newlines = snap.count_part(p, &r);
            self.push(p.part(r, newlines));
            Ok(())
        });
    }
}

impl Piece {
    fn part(&self, r: Range<u64>, newlines: Option<u64>) -> Piece {
        Piece {
            text: match &self.text {
                Text::File(o) => Text::File(o + r.start),
                Text::Added(b, o) => Text::Added(b.clone(), o + r.start as usize),
            },
            len: r.end - r.start,
            newlines,
        }
    }
}

impl Snapshot {
    fn count_part(&self, p: &Piece, r: &Range<u64>) -> Option<u64> {
        if *r == (0..p.len) && p.newlines.is_some() {
            return p.newlines;
        }
        self.newlines_in(&p.text, r.clone())
    }

    /// The pieces with `range` replaced by `text`.
    fn splice(&self, range: Range<u64>, text: Arc<[u8]>) -> SumTree<Piece> {
        let mut c = self.tree.cursor::<Sum>(());
        let mut out = c.slice(&At(range.start), Bias::Right);
        if let Some(p) = c.item() {
            let r = 0..range.start - c.start().len;
            if r.end > 0 {
                out.push(p.part(r.clone(), self.count_part(p, &r)), ());
            }
        }
        if !text.is_empty() {
            out.push(
                Piece {
                    len: text.len() as u64,
                    newlines: Some(self.codec.count_newlines(&text)),
                    text: Text::Added(text, 0),
                },
                (),
            );
        }
        c.seek_forward(&At(range.end), Bias::Right);
        if let Some(p) = c.item() {
            let r = range.end - c.start().len..p.len;
            out.push(p.part(r.clone(), self.count_part(p, &r)), ());
            c.next();
        }
        out.append(c.suffix(), ());
        out
    }
}

// ----- what to look for ----------------------------------------------------------------------

/// Something to find.
#[derive(Clone)]
pub struct Query {
    regex: regex::bytes::Regex,
    whole_word: bool,
    pub is_regex: bool,
    overlap: u64,
}

impl Query {
    /// `text` to be found in a document read as `codec`. A regular
    /// expression is one of the `regex` crate; `^` and `$` are the ends of
    /// lines.
    pub fn new(
        text: &str,
        match_case: bool,
        whole_word: bool,
        is_regex: bool,
        codec: Codec,
    ) -> Result<Query, String> {
        if text.is_empty() {
            return Err("Nothing to find".into());
        }
        let mut overlap = OVERLAP;
        let (pattern, unicode) = if is_regex {
            if codec.is_utf8() {
                (text.to_string(), true)
            } else if text.is_ascii() && codec.unit() == 1 {
                (text.to_string(), false)
            } else {
                return Err(
                    "Regular expressions need a UTF-8 document (or, in ANSI, plain ASCII)".into(),
                );
            }
        } else {
            overlap = text.len() as u64 * 4 + 16;
            if codec.is_utf8() {
                (regex::escape(text), true)
            } else {
                // the bytes of each character, in either case
                let mut p = String::new();
                for c in text.chars() {
                    let mut forms = vec![codec.encode(c.encode_utf8(&mut [0; 4]))];
                    if !match_case {
                        for s in [c.to_lowercase().to_string(), c.to_uppercase().to_string()] {
                            let b = codec.encode(&s);
                            if codec.decode(&b) == s && !forms.contains(&b) {
                                forms.push(b);
                            }
                        }
                    }
                    let forms: Vec<String> = forms
                        .iter()
                        .map(|f| f.iter().map(|b| format!("\\x{b:02X}")).collect())
                        .collect();
                    p.push_str(&format!("(?:{})", forms.join("|")));
                }
                (p, false)
            }
        };
        let regex = regex::bytes::RegexBuilder::new(&pattern)
            .unicode(unicode)
            .case_insensitive(!match_case && (is_regex || codec.is_utf8()))
            .multi_line(true)
            .crlf(codec.newline == b'\n')
            .build()
            .map_err(|e| match e {
                regex::Error::Syntax(s) => {
                    // the last line says what is wrong
                    s.lines()
                        .last()
                        .unwrap_or("Invalid regular expression")
                        .to_string()
                }
                e => e.to_string(),
            })?;
        Ok(Query {
            regex,
            whole_word,
            is_regex,
            overlap,
        })
    }

    /// The matches that begin in `part` of `hay`.
    fn matches(&self, hay: &[u8], part: Range<usize>, codec: Codec, out: &mut Vec<Range<usize>>) {
        out.clear();
        let mut at = part.start;
        while at < part.end {
            let Some(m) = self.regex.find_at(hay, at) else {
                break;
            };
            if m.start() >= part.end {
                break;
            }
            // UTF-16: only whole code units; the chunks begin at one
            let aligned = ((m.start() - part.start) as u64).is_multiple_of(codec.unit());
            if m.is_empty() || !aligned || (self.whole_word && !is_word(hay, m.range(), codec)) {
                at = m.start() + 1;
                continue;
            }
            out.push(m.range());
            at = m.end();
        }
    }
}

fn is_word(hay: &[u8], m: Range<usize>, codec: Codec) -> bool {
    let word = |c: Option<char>| c.is_some_and(is_word_char);
    let after = (m.end < hay.len()).then(|| codec.first_char(&hay[m.end..]).0);
    let inside = codec.chars(&hay[m.clone()]);
    let first = inside.first().map(|c| c.1);
    let last = inside.last().map(|c| c.1);
    !(word(first) && word(codec.char_before(&hay[..m.start])) || word(last) && word(after))
}

/// What a match is replaced with.
pub enum Replacement {
    Text(Arc<[u8]>),
    /// With the groups of a regular expression in it.
    Template(Vec<u8>),
}

impl Replacement {
    pub fn new(text: &str, query: &Query, codec: Codec) -> Replacement {
        if !query.is_regex {
            return Replacement::Text(codec.encode(text).into());
        }
        // $1 and \1, as in Notepad++; \n, \r and \t
        let mut t = String::new();
        let mut chars = text.chars().peekable();
        while let Some(c) = chars.next() {
            match (c, chars.peek().copied()) {
                ('$' | '\\', Some(d)) if d.is_ascii_digit() => {
                    t.push_str("${");
                    t.push(d);
                    t.push('}');
                    chars.next();
                }
                ('$', Some('{')) => t.push('$'),
                ('$', Some('&')) => {
                    t.push_str("${0}");
                    chars.next();
                }
                ('$', next) => {
                    t.push_str("$$");
                    if next == Some('$') {
                        chars.next();
                    }
                }
                ('\\', Some(e)) => {
                    chars.next();
                    match e {
                        'n' => t.push('\n'),
                        'r' => t.push('\r'),
                        't' => t.push('\t'),
                        '$' => t.push_str("$$"),
                        e => t.push(e),
                    }
                }
                _ => t.push(c),
            }
        }
        Replacement::Template(codec.encode(&t))
    }

    /// For the match that begins at `start` of `hay`.
    fn bytes(&self, query: &Query, hay: &[u8], start: usize) -> Arc<[u8]> {
        match self {
            Replacement::Text(b) => b.clone(),
            Replacement::Template(t) => {
                let mut out = Vec::new();
                if let Some(c) = query.regex.captures_at(hay, start) {
                    c.expand(t, &mut out);
                }
                out.into()
            }
        }
    }
}

// ----- the document --------------------------------------------------------------------------

/// Anchor and caret, as byte offsets.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Select {
    pub anchor: u64,
    pub caret: u64,
}

impl Select {
    pub fn range(self) -> Range<u64> {
        self.anchor.min(self.caret)..self.anchor.max(self.caret)
    }

    pub fn is_empty(self) -> bool {
        self.anchor == self.caret
    }
}

/// What the file on the disk holds.
struct Base {
    /// Another one for every file and every save.
    id: u64,
    /// The pieces that were saved; none while the file is the one that was
    /// opened.
    tree: Option<SumTree<Piece>>,
    stamp: Option<Stamp>,
}

impl Base {
    fn new(tree: Option<SumTree<Piece>>, stamp: Option<Stamp>) -> Base {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        Base {
            id: NEXT.fetch_add(1, Ordering::Relaxed),
            tree,
            stamp,
        }
    }
}

struct Step {
    tree: SumTree<Piece>,
    state: u64,
    sel: Select,
}

/// A document that stays on the disk: see the module.
pub struct HugeDoc {
    snap: Snapshot,
    path: PathBuf,
    pub sel: Select,
    pub eol: Eol,
    undo: Vec<Step>,
    redo: Vec<Step>,
    /// Numbers the states of the text: equal numbers, equal text.
    state: u64,
    last_state: u64,
    saved_state: Option<u64>,
    /// Counts the changes, undo and redo included.
    revision: u64,
    /// Where typing goes on in the undo step it began.
    typing_at: Option<u64>,
    /// While changes are one undo step: whether it has begun.
    group: Option<bool>,
    base: Base,
    /// The state that is being saved.
    saving: Option<(u64, SumTree<Piece>)>,
    log: edits::Log,
}

impl Drop for HugeDoc {
    fn drop(&mut self) {
        self.snap.index.stop.store(true, Ordering::Relaxed);
    }
}

impl HugeDoc {
    /// Opens `path`, reading a few samples of it to tell its encoding
    /// (unless `charset` says it) and line ending. The lines are counted on
    /// another thread: see [`Snapshot::counted`].
    pub fn open(path: &Path, charset: Option<Encoding>) -> io::Result<HugeDoc> {
        let source = Source::open(path)?;
        let head = samples(&source);
        let encoding = match charset {
            Some(c) => crate::decode_as(&head, c).1,
            None => decode(&head).1,
        };
        let eol = first_eol(&head, encoding).unwrap_or_else(Eol::platform_default);
        let index = Index::new(source.len);
        let codec = Codec {
            encoding,
            newline: if eol == Eol::Mac { b'\r' } else { b'\n' },
        };
        Ok(HugeDoc::over(source, index, codec, eol, path))
    }

    fn over(source: Source, index: Index, codec: Codec, eol: Eol, path: &Path) -> HugeDoc {
        let doc = HugeDoc::uncounted(source, index, codec, eol, path);
        doc.count();
        doc
    }

    /// Counts the lines on another thread.
    fn count(&self) {
        let (index, source) = (self.snap.index.clone(), self.snap.source.clone());
        let codec = self.snap.codec;
        std::thread::spawn(move || index.fill(&source, codec));
    }

    fn uncounted(source: Source, index: Index, codec: Codec, eol: Eol, path: &Path) -> HugeDoc {
        let base = Base::new(None, source.stamp());
        let snap = Snapshot {
            tree: whole(source.len),
            source: Arc::new(source),
            index: Arc::new(index),
            codec,
        };
        let at = snap.start();
        HugeDoc {
            snap,
            path: path.to_path_buf(),
            sel: Select {
                anchor: at,
                caret: at,
            },
            eol,
            undo: Vec::new(),
            redo: Vec::new(),
            state: 0,
            last_state: 0,
            saved_state: Some(0),
            revision: 0,
            typing_at: None,
            group: None,
            base,
            saving: None,
            log: Default::default(),
        }
    }

    /// Makes the changes from now on one undo step, until it is called
    /// with false (a macro).
    pub fn group(&mut self, open: bool) {
        self.group = open.then_some(false);
        self.typing_at = None;
    }

    pub fn snapshot(&self) -> &Snapshot {
        &self.snap
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn encoding(&self) -> Encoding {
        self.snap.codec.encoding
    }

    /// Reads the same bytes in another encoding ("Encode in"). Not between
    /// one- and two-byte ones, nor to or from one with a byte order mark.
    pub fn set_encoding(&mut self, encoding: Encoding) -> bool {
        let new = Codec {
            encoding,
            ..self.snap.codec
        };
        if new.unit() != 1 || self.snap.codec.unit() != 1 || !new.bom().is_empty() {
            return false;
        }
        if !self.snap.codec.bom().is_empty() {
            return false;
        }
        self.snap.codec = new;
        self.log.edits.push(Edit::Encoding(encoding));
        self.typing_at = None;
        self.revision += 1;
        true
    }

    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub fn is_dirty(&self) -> bool {
        self.saved_state != Some(self.state)
    }

    /// The text as it is now is about to be saved.
    pub fn save_begins(&mut self) {
        self.saving = Some((self.state, self.snap.tree.clone()));
    }

    /// The text of the state `state` is now in the file at `path`, which
    /// has the stamp `stamp`.
    pub fn mark_saved(&mut self, state: u64, path: &Path, stamp: Option<Stamp>) {
        let tree = match self.saving.take() {
            Some((s, tree)) if s == state => Some(tree),
            _ => (state == self.state).then(|| self.snap.tree.clone()),
        };
        // without it the changes since then cannot be told from the file
        let stamp = stamp.or_else(|| stamp_of(path)).filter(|_| tree.is_some());
        self.base = Base::new(tree, stamp);
        self.forget_edits();
        self.saved_state = Some(state);
        self.path = path.to_path_buf();
        self.typing_at = None;
    }

    /// The file is not where it belongs yet (its server did not take it).
    pub fn mark_unsaved(&mut self) {
        self.saved_state = None;
        self.checkpoint();
    }

    /// Which text this is, for [`HugeDoc::mark_saved`].
    pub fn state(&self) -> u64 {
        self.state
    }

    /// Now and then: once the lines of the file are counted, so are those
    /// of the pieces made before that.
    pub fn settle(&mut self) {
        if self.snap.tree.summary().unknown == 0 || !self.snap.index.done() {
            return;
        }
        let snap = &self.snap;
        let pieces: Vec<Piece> = snap
            .tree
            .iter()
            .map(|p| {
                let newlines = snap.count_part(p, &(0..p.len));
                p.part(0..p.len, newlines)
            })
            .collect();
        self.snap.tree = SumTree::from_iter(pieces, ());
    }

    /// Whether the next change begins an undo step. `goes_on`: not by
    /// itself.
    fn begins_step(&mut self, goes_on: bool) -> bool {
        let grouped = self
            .group
            .as_mut()
            .is_some_and(|g| std::mem::replace(g, true));
        !goes_on && !grouped
    }

    fn change(&mut self, tree: SumTree<Piece>, step: bool) {
        if step {
            self.undo.push(Step {
                tree: self.snap.tree.clone(),
                state: self.state,
                sel: self.sel,
            });
            if self.undo.len() > MAX_UNDO {
                self.undo.remove(0);
            }
        }
        self.redo.clear();
        self.log.changed(self.state, step);
        self.last_state += 1;
        self.state = self.last_state;
        self.revision += 1;
        self.snap.tree = tree;
        self.typing_at = None;
    }

    /// Replaces `range` with `text`; the caret goes after it. `typing`
    /// joins the undo step of what was typed just before.
    pub fn replace(&mut self, range: Range<u64>, text: &str, typing: bool) {
        let start = range.start.clamp(self.snap.start(), self.snap.len());
        let end = range.end.clamp(start, self.snap.len());
        let bytes = self.snap.codec.encode(text);
        if start == end && bytes.is_empty() {
            return;
        }
        let goes_on = typing && start == end && self.typing_at == Some(start);
        let step = self.begins_step(goes_on && self.saved_state != Some(self.state));
        self.put(start..end, bytes.into(), goes_on, step);
        self.typing_at = typing.then_some(self.sel.caret);
    }

    /// Replaces `range`, which is in the document. `goes_on`: with the
    /// piece before it, if that is short.
    fn put(&mut self, range: Range<u64>, bytes: Arc<[u8]>, goes_on: bool, step: bool) {
        self.log.edits.push(Edit::Put {
            goes_on,
            step,
            sel: self.sel,
            range: range.clone(),
            bytes: bytes.clone(),
        });
        let Range { start, end } = range;
        let caret = start + bytes.len() as u64;
        let (mut from, mut text) = (start, bytes);
        if goes_on {
            // into the piece typed so far
            let mut c = self.snap.tree.cursor::<Sum>(());
            c.seek(&At(start), Bias::Left);
            if let Some(Piece {
                text: Text::Added(b, o),
                len,
                ..
            }) = c.item()
            {
                if c.start().len + len == start && *len as usize + text.len() <= MERGE {
                    text = [&b[*o..o + *len as usize], &text[..]].concat().into();
                    from = c.start().len;
                }
            }
        }
        let tree = self.snap.splice(from..end, text);
        self.change(tree, step);
        self.sel = Select {
            anchor: caret,
            caret,
        };
    }

    /// Takes the result of a Replace All made from the current text.
    pub fn apply(&mut self, new: Replaced) {
        let step = self.begins_step(false);
        self.log.edits.push(self.tree_edit(new.0.clone(), step));
        self.change(new.0, step);
        let at = self.snap.snap(self.sel.caret);
        self.sel = Select {
            anchor: at,
            caret: at,
        };
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    pub fn undo(&mut self) -> bool {
        self.step(true)
    }

    pub fn redo(&mut self) -> bool {
        self.step(false)
    }

    fn step(&mut self, back: bool) -> bool {
        if let Some(begun) = &mut self.group {
            *begun = false;
        }
        let popped = if back {
            self.undo.pop()
        } else {
            self.redo.pop()
        };
        let Some(s) = popped else {
            return false;
        };
        if !self.log.goes_to(s.state, self.state, self.sel) {
            let edit = self.tree_edit(s.tree.clone(), true);
            self.log.edits.push(edit);
        }
        let now = Step {
            tree: std::mem::replace(&mut self.snap.tree, s.tree),
            state: self.state,
            sel: self.sel,
        };
        if back {
            self.redo.push(now);
        } else {
            self.undo.push(now);
        }
        self.state = s.state;
        self.sel = s.sel;
        self.typing_at = None;
        self.revision += 1;
        true
    }

    /// The document after its file grew (View > Monitoring): the lines
    /// counted so far stay counted. `None` when the file is another one
    /// now, or this document has unsaved changes.
    pub fn grown(&self) -> Option<HugeDoc> {
        if self.is_dirty() || !self.undo.is_empty() {
            return None;
        }
        let new = Source::open(&self.path).ok()?;
        let old = &self.snap.source;
        if new.len < old.len {
            return None;
        }
        // the same beginning, and the same bytes where the old one ended
        let n = old.len.min(4096) as usize;
        for at in [0, old.len - n as u64] {
            let (mut a, mut b) = (vec![0; n], vec![0; n]);
            old.read(at, &mut a);
            new.read(at, &mut b);
            if a != b {
                return None;
            }
        }
        let index = Index::continued(&self.snap.index, new.len);
        let mut doc = HugeDoc::over(new, index, self.snap.codec, self.eol, &self.path);
        doc.sel = self.sel;
        doc.revision = self.revision + 1;
        Some(doc)
    }

    /// For [`Saved::Waiting`]: closes the document's file, moves `temp`
    /// to `path` and opens that. The undo steps are gone, as they need the
    /// old file.
    pub fn move_to(self, temp: &Path, path: &Path) -> io::Result<HugeDoc> {
        let (codec, eol, sel, revision) = (self.snap.codec, self.eol, self.sel, self.revision);
        drop(self);
        // a search that is being cancelled may hold the file for a moment
        let mut tries = 0;
        while let Err(e) = crate::safe_write::rename(temp, path) {
            // it has its name, and a drive that failed could not flush that
            if !temp.exists() {
                return Err(e);
            }
            tries += 1;
            if tries == 20 {
                return Err(io::Error::new(
                    e.kind(),
                    format!("{e}\nYour document was saved as \"{}\".", temp.display()),
                ));
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        let source = Source::open(path)?;
        let index = Index::new(source.len);
        let mut doc = HugeDoc::over(source, index, codec, eol, path);
        doc.sel = sel;
        doc.revision = revision + 1;
        Ok(doc)
    }
}

/// The whole file as one piece.
fn whole(len: u64) -> SumTree<Piece> {
    let mut tree = SumTree::new(());
    if len > 0 {
        tree.push(
            Piece {
                text: Text::File(0),
                len,
                newlines: None,
            },
            (),
        );
    }
    tree
}

/// The start of the file and lines from places all over it, to tell the
/// encoding by.
fn samples(source: &Source) -> Vec<u8> {
    const HEAD: u64 = 256 * 1024;
    const SAMPLE: u64 = 16 * 1024;
    let mut out = vec![0u8; source.len.min(HEAD) as usize];
    source.read(0, &mut out);
    let wide = out.starts_with(&[0xFF, 0xFE]) || out.starts_with(&[0xFE, 0xFF]);
    if source.len > HEAD {
        // whole characters: cut at the last line, or at an ASCII byte
        if let Some(p) = out.iter().rposition(|b| *b < 0x80) {
            if !wide {
                out.truncate(p + 1);
            }
        }
        if !wide {
            for i in 1..=8 {
                let at = (source.len - SAMPLE) / 8 * i;
                let mut buf = vec![0u8; SAMPLE as usize];
                source.read(at, &mut buf);
                let from = buf.iter().position(|b| *b < 0x80);
                let to = buf.iter().rposition(|b| *b < 0x80);
                if let (Some(a), Some(b)) = (from, to) {
                    out.extend_from_slice(&buf[a..=b]);
                }
            }
        }
    }
    out
}

fn first_eol(head: &[u8], encoding: Encoding) -> Option<Eol> {
    let codec = Codec {
        encoding,
        newline: b'\n',
    };
    let unit = codec.unit() as usize;
    match codec.find_newline(head) {
        Some(p) if p >= unit && codec.is_unit(&head[p - unit..], b'\r') => Some(Eol::Windows),
        Some(_) => Some(Eol::Unix),
        None => {
            let mac = Codec {
                newline: b'\r',
                ..codec
            };
            mac.find_newline(head).map(|_| Eol::Mac)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    pub(super) struct Temp(pub(super) PathBuf);

    impl Temp {
        pub(super) fn new(name: &str, bytes: &[u8]) -> Temp {
            let dir = std::env::temp_dir().join(format!("nex_huge_{}_{name}", std::process::id()));
            std::fs::create_dir_all(&dir).unwrap();
            let path = dir.join("file.txt");
            std::fs::write(&path, bytes).unwrap();
            Temp(path)
        }

        pub(super) fn open(&self) -> HugeDoc {
            let mut doc = HugeDoc::open(&self.0, None).unwrap();
            while !doc.snapshot().index.done() {
                std::thread::yield_now();
            }
            doc.settle();
            doc
        }
    }

    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(self.0.parent().unwrap());
        }
    }

    pub(super) fn all(doc: &HugeDoc) -> Vec<u8> {
        doc.snapshot().read(0..u64::MAX)
    }

    /// A small generator of numbers, the same every run.
    pub(super) struct Rng(pub(super) u64);
    impl Rng {
        pub(super) fn below(&mut self, n: u64) -> u64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            self.0 % n.max(1)
        }
    }

    /// Lines, offsets and rows of `doc` against its bytes in memory.
    pub(super) fn check(doc: &HugeDoc, text: &[u8]) {
        let s = doc.snapshot();
        assert_eq!(s.len(), text.len() as u64);
        assert!(all(doc) == text);
        let starts: Vec<u64> = std::iter::once(0)
            .chain(memchr::memchr_iter(b'\n', text).map(|p| p as u64 + 1))
            .collect();
        assert_eq!(s.lines(), Some(starts.len() as u64));
        let step = (starts.len() / 50).max(1);
        for (i, &at) in starts.iter().enumerate().step_by(step) {
            assert_eq!(s.line_start(i as u64), Some(at), "line {i}");
            assert_eq!(s.line_of(at), Some(i as u64));
            if at > 0 {
                assert_eq!(s.line_of(at - 1), Some(i as u64 - 1));
            }
        }
        assert_eq!(s.line_start(starts.len() as u64 + 5), Some(s.len()));
    }

    #[test]
    fn edits_undo_and_lines() {
        let mut rng = Rng(42);
        let mut text = Vec::new();
        for i in 0..60_000 {
            text.extend_from_slice(
                format!("line {i} {}\n", "x".repeat(rng.below(20) as usize)).as_bytes(),
            );
        }
        let file = Temp::new("edits", &text);
        let mut doc = file.open();
        check(&doc, &text);
        let original = text.clone();
        let mut states = Vec::new();
        for _ in 0..300 {
            states.push(text.clone());
            let a = rng.below(text.len() as u64 + 1);
            let b = (a + rng.below(300_000) * rng.below(2)).min(text.len() as u64);
            let new = ["", "a", "new\nlines\n", "\n"][rng.below(4) as usize];
            if a == b && new.is_empty() {
                states.pop();
                continue;
            }
            doc.replace(a..b, new, false);
            text.splice(a as usize..b as usize, new.bytes());
        }
        check(&doc, &text);
        assert!(doc.is_dirty());
        let last = text.clone();
        while let Some(before) = states.pop() {
            assert!(doc.undo());
            assert!(all(&doc) == before);
        }
        assert!(!doc.undo() && !doc.is_dirty());
        check(&doc, &original);
        while doc.redo() {}
        check(&doc, &last);
    }

    #[test]
    fn typing_is_one_step() {
        let file = Temp::new("typing", b"ab");
        let mut doc = file.open();
        for c in ["1", "2", "3"] {
            let at = doc.sel.caret.max(1);
            doc.replace(at..at, c, true);
        }
        assert_eq!(all(&doc), b"a123b");
        assert!(doc.undo());
        assert_eq!(all(&doc), b"ab");
        assert!(!doc.can_undo() && !doc.is_dirty());
        assert!(doc.redo());
        assert_eq!(all(&doc), b"a123b");
        // the saved state is one undo comes back to
        doc.replace(4..4, "4", true);
        doc.mark_saved(doc.state(), &file.0, None);
        doc.replace(5..5, "5", true);
        assert!(doc.undo() && !doc.is_dirty());
        assert_eq!(all(&doc), b"a1234b");
    }

    /// Going down by `row_end` and up by `row_start` gives the same rows.
    fn rows(doc: &HugeDoc) -> Vec<u64> {
        let s = doc.snapshot();
        let mut down = vec![s.start()];
        while let (_, Some(next)) = s.row_end(*down.last().unwrap()) {
            assert!(next > *down.last().unwrap());
            down.push(next);
        }
        let mut up = vec![s.row_start(s.len())];
        while *up.last().unwrap() > s.start() {
            let prev = s.row_start(*up.last().unwrap() - 1);
            assert!(prev < *up.last().unwrap());
            up.push(prev);
        }
        up.reverse();
        assert_eq!(down, up);
        down
    }

    #[test]
    fn long_lines_make_rows() {
        let mut rng = Rng(7);
        let mut text = String::new();
        for _ in 0..60 {
            let n = [0, 10, 5000, 9000, 20_000, 100_000][rng.below(6) as usize];
            for _ in 0..rng.below(n + 1) {
                text.push(['a', '\u{e9}', '\u{20ac}', '\u{1f600}'][rng.below(4) as usize]);
            }
            text.push_str(["\n", "\r\n"][rng.below(2) as usize]);
        }
        let doc = Temp::new("rows", text.as_bytes()).open();
        let starts = rows(&doc);
        assert!(starts.windows(2).all(|w| w[1] - w[0] <= 3 * SEGMENT));
        // a row never begins inside a character
        assert!(starts.iter().all(|s| text.is_char_boundary(*s as usize)));
        for (i, _) in text.match_indices('\n') {
            assert!(starts.contains(&(i as u64 + 1)));
        }
        // one line without an end, and an empty file
        let doc = Temp::new("one_line", &vec![b'x'; 3_000_000]).open();
        assert_eq!(rows(&doc).len(), 3_000_000 / SEGMENT as usize + 1);
        assert_eq!(rows(&Temp::new("empty", b"").open()), [0]);
    }

    #[test]
    fn characters_and_encodings() {
        let doc = Temp::new("crlf", "a\u{e9}\r\n\u{1f600}b".as_bytes()).open();
        let s = doc.snapshot();
        assert_eq!(doc.eol, Eol::Windows);
        let mut at = 0;
        let mut seen = vec![0];
        while at < s.len() {
            at = s.next_char(at);
            seen.push(at);
        }
        assert_eq!(seen, [0, 1, 3, 5, 9, 10]);
        for w in seen.windows(2).rev() {
            assert_eq!(s.prev_char(w[1]), w[0]);
        }
        assert_eq!(s.snap(2), 1);
        assert_eq!(s.snap(7), 5);

        // UTF-16, with a character whose low byte is that of a line feed
        for encoding in [Encoding::Utf16LeBom, Encoding::Utf16BeBom] {
            let text = "one\u{010a}\u{0a00}\r\ntwo\r\n\u{1f600}three";
            let file = Temp::new(&format!("{encoding:?}"), &encode(text, encoding));
            let mut doc = file.open();
            assert_eq!(doc.encoding(), encoding);
            let s = doc.snapshot().clone();
            assert_eq!((s.lines(), s.start()), (Some(3), 2));
            assert_eq!(s.text(2..u64::MAX), text);
            let (end, next) = s.row_end(2);
            assert_eq!(s.text(2..end), "one\u{010a}\u{0a00}");
            assert_eq!(next, s.line_start(1));
            let q = Query::new("THREE", false, true, false, s.codec()).unwrap();
            let none = s.find(&q, 2, false, false, &Progress::default()).unwrap();
            assert_eq!(none.map(|r| s.text(r)).as_deref(), Some("three"));
            doc.replace(2..2, "\u{e9}\n", false);
            assert_eq!(doc.snapshot().lines(), Some(4));
            assert!(all(&doc) == encode(&format!("\u{e9}\n{text}"), encoding));
        }

        // classic Mac
        let doc = Temp::new("mac", b"a\rb\rc").open();
        assert_eq!((doc.eol, doc.snapshot().lines()), (Eol::Mac, Some(3)));
    }

    #[test]
    fn finds_across_chunks() {
        let mut text = vec![b'.'; CHUNK as usize * 2 + 100];
        let places = [
            0,
            CHUNK as usize - 3,
            CHUNK as usize * 2 - 6,
            CHUNK as usize * 2 + 94,
        ];
        for p in places {
            text[p..p + 6].copy_from_slice(b"Needle");
        }
        let doc = Temp::new("find", &text).open();
        let s = doc.snapshot();
        let p = Progress::default();
        for (what, case, regex) in [
            ("Needle", true, false),
            ("nEEDLE", false, false),
            ("Ne+dle", true, true),
        ] {
            let q = Query::new(what, case, false, regex, s.codec()).unwrap();
            let mut found = Vec::new();
            s.find_all(&q, &p, |m| found.extend_from_slice(m)).unwrap();
            assert_eq!(found, places.map(|p| p as u64));
            // next, from each to the next, round to the first
            let mut at = 1;
            for want in [1, 2, 3, 0] {
                let m = s.find(&q, at, false, true, &p).unwrap().unwrap();
                assert_eq!(m.start, places[want] as u64);
                at = m.start + 1;
            }
            // previous
            let mut at = s.len();
            for want in [3, 2, 1, 0, 3] {
                let m = s.find(&q, at, true, true, &p).unwrap().unwrap();
                assert_eq!(m.start, places[want] as u64);
                at = m.start;
            }
        }
        let q = Query::new("needle", true, false, false, s.codec()).unwrap();
        assert_eq!(s.find(&q, 0, false, true, &p).unwrap(), None);
        p.cancel();
        assert!(s.find(&q, 0, false, true, &p).is_err());
        assert!(Query::new("(", true, false, true, s.codec()).is_err());
    }

    #[test]
    fn whole_words_and_lines() {
        let doc = Temp::new("words", b"cat concat cat's\ncat\n").open();
        let s = doc.snapshot();
        let count = |q: Query| {
            let mut n = 0;
            s.find_all(&q, &Progress::default(), |m| n += m.len())
                .unwrap();
            n
        };
        assert_eq!(
            count(Query::new("cat", true, false, false, s.codec()).unwrap()),
            4
        );
        assert_eq!(
            count(Query::new("cat", true, true, false, s.codec()).unwrap()),
            3
        );
        assert_eq!(
            count(Query::new("^cat$", true, false, true, s.codec()).unwrap()),
            1
        );
    }

    #[test]
    fn replaces_all() {
        let mut text = String::new();
        for i in 0..200_000 {
            text.push_str(&format!("key{i}=value{i}\n"));
        }
        let file = Temp::new("replace", text.as_bytes());
        let mut doc = file.open();
        doc.replace(3..4, "zero\n", false);
        let mut want = text.clone();
        want.replace_range(3..4, "zero\n");
        let p = Progress::default();
        let replace = |doc: &HugeDoc, what: &str, with: &str, regex: bool, r: Range<u64>| {
            let s = doc.snapshot();
            let q = Query::new(what, true, false, regex, s.codec()).unwrap();
            let with = Replacement::new(with, &q, s.codec());
            s.replace_all(&q, &with, r, 1_000_000, &p).unwrap()
        };
        let len = doc.snapshot().len();
        let (new, n) = replace(&doc, "value", "v\n", false, 0..len);
        assert_eq!(n, 200_000);
        doc.apply(new);
        want = want.replace("value", "v\n");
        check(&doc, want.as_bytes());
        // groups, and only in a range
        let to = doc.snapshot().line_start(6).unwrap();
        let (new, n) = replace(&doc, r"key(\d+)=", r"$1:\1\t", true, 0..to);
        assert_eq!(n, 2);
        doc.apply(new);
        want = want
            .replacen("key1=", "1:1\t", 1)
            .replacen("key2=", "2:2\t", 1);
        check(&doc, want.as_bytes());
        doc.undo();
        doc.undo();
        doc.undo();
        check(&doc, text.as_bytes());
        let s = doc.snapshot();
        let q = Query::new("key", true, false, false, s.codec()).unwrap();
        let with = Replacement::new("k", &q, s.codec());
        assert!(s.replace_all(&q, &with, 0..s.len(), 1000, &p).is_err());
    }

    #[test]
    fn saves_in_place_and_elsewhere() {
        let text = "0123456789\n".repeat(900_000);
        let file = Temp::new("save", text.as_bytes());
        let mut doc = file.open();
        doc.replace(5..5, "NEW", false);
        let mut want = text.clone().into_bytes();
        want.splice(5..5, *b"NEW");
        let p = Progress::default();
        assert_eq!(doc.snapshot().save(&file.0, &p).unwrap(), Saved::Done);
        assert!(std::fs::read(&file.0).unwrap() == want);
        doc.mark_saved(doc.state(), &file.0, None);
        assert!(!doc.is_dirty());
        // undo still works after the file was replaced, and saves again
        assert!(doc.undo() && doc.is_dirty());
        assert!(all(&doc) == text.as_bytes());
        doc.snapshot().save(&file.0, &p).unwrap();
        assert!(std::fs::read(&file.0).unwrap() == text.as_bytes());
        // a copy
        let copy = file.0.with_file_name("copy.txt");
        doc.snapshot().save(&copy, &p).unwrap();
        assert!(std::fs::read(&copy).unwrap() == text.as_bytes());
        // cancelled: the file is as it was, and nothing is left over
        p.cancel();
        assert!(doc.snapshot().save(&copy, &p).is_err());
        assert_eq!(
            std::fs::read_dir(file.0.parent().unwrap()).unwrap().count(),
            2
        );
        // the way around a file that cannot be replaced while it is open
        doc.redo();
        let temp = file.0.with_file_name("temp");
        std::fs::write(&temp, all(&doc)).unwrap();
        let path = file.0.clone();
        let doc = doc.move_to(&temp, &path).unwrap();
        assert!(!doc.is_dirty() && !temp.exists());
        assert!(all(&doc) == want);
    }

    #[test]
    fn a_file_changed_by_others() {
        use std::io::Write;
        let text = "a line of a log\n".repeat(50_000);
        let file = Temp::new("grown", text.as_bytes());
        let doc = file.open();
        let mut f = std::fs::OpenOptions::new()
            .append(true)
            .open(&file.0)
            .unwrap();
        f.write_all(b"more\n").unwrap();
        // what was opened stays
        assert!(all(&doc) == text.as_bytes());
        let grown = doc.grown().unwrap();
        while !grown.snapshot().index.done() {
            std::thread::yield_now();
        }
        let mut grown = grown;
        grown.settle();
        check(&grown, format!("{text}more\n").as_bytes());
        // cut short: no save may write zeros over it
        // (Windows does not let a handle that only appends cut the file)
        drop(f);
        let f = std::fs::OpenOptions::new()
            .write(true)
            .open(&file.0)
            .unwrap();
        f.set_len(10).unwrap();
        assert!(doc.grown().is_none());
        assert_eq!(doc.snapshot().read(0..12).len(), 12);
        assert!(doc.snapshot().save(&file.0, &Progress::default()).is_err());
        assert_eq!(std::fs::metadata(&file.0).unwrap().len(), 10);
    }

    /// `cargo test --release -p nex-core huge_timing -- --ignored --nocapture`
    /// with NEX_HUGE_FILE naming a file of several gigabytes.
    #[test]
    #[ignore]
    fn huge_timing() {
        let path = PathBuf::from(std::env::var("NEX_HUGE_FILE").unwrap());
        let t = std::time::Instant::now();
        let mut lap = {
            let mut last = t;
            move |what: &str| {
                println!("{what}: {:.2?}", last.elapsed());
                last = std::time::Instant::now();
            }
        };
        let mut doc = HugeDoc::open(&path, None).unwrap();
        lap("open");
        let s = doc.snapshot().clone();
        let mid = s.row_start(s.len() / 2);
        s.row_end(mid);
        lap("a row in the middle");
        while !s.index.done() {
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        lap("count the lines");
        doc.settle();
        let s = doc.snapshot().clone();
        let lines = s.lines().unwrap();
        lap("settle");
        s.line_start(lines - 10).unwrap();
        lap("go to line");
        let p = Progress::default();
        for (what, case, regex) in [
            ("no such text", true, false),
            ("no such text", false, false),
            (r"no such \d+", true, true),
        ] {
            let q = Query::new(what, case, false, regex, s.codec()).unwrap();
            assert_eq!(s.find(&q, 0, false, true, &p).unwrap(), None);
            lap(&format!(
                "search it all: {what:?} case {case} regex {regex}"
            ));
        }
        doc.replace(mid..mid, "typed\n", true);
        lap("an edit in the middle");
        doc.snapshot()
            .save(&path.with_extension("saved"), &p)
            .unwrap();
        lap("save");
        println!("{} bytes, {lines} lines", s.len());
    }
}
