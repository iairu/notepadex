//! The records of a table's text. They are kept in blocks of some hundred,
//! each with its own piece of the text: after a change, only the blocks it
//! is in are read again, and the others move along.
//!
//! Places in the text are bytes of [`nex_core::Document::rope`].

use super::edits::At;
use super::formula::{self, Cells, Plain, Res};
use nex_core::Document;
use std::cell::OnceCell;
use std::ops::Range;

/// A block is closed when its text is this long, in bytes.
const BLOCK: usize = 16 * 1024;
/// The text is read this much at a time.
const READ: usize = 64 * 1024;

/// A text to read a table from.
pub trait Text {
    /// In bytes.
    fn len(&self) -> usize;
    /// Adds about `count` bytes from `from` on to `out`: whole chars, and at
    /// least one unless the text ends there.
    fn read(&self, from: usize, count: usize, out: &mut String);
}

impl Text for str {
    fn len(&self) -> usize {
        self.len()
    }

    fn read(&self, from: usize, count: usize, out: &mut String) {
        let mut to = (from + count).min(self.len());
        while !self.is_char_boundary(to) {
            to += 1;
        }
        out.push_str(&self[from..to]);
    }
}

impl Text for Document {
    fn len(&self) -> usize {
        self.len_bytes()
    }

    fn read(&self, from: usize, count: usize, out: &mut String) {
        self.read_bytes(from, count, out);
    }
}

#[derive(Debug, Clone, Copy)]
struct Row {
    /// Its text in the block, without its line ending.
    start: u32,
    end: u32,
    /// The first of its fields.
    first: u32,
}

/// Some records, and the blank lines among them. Places are bytes of `text`.
#[derive(Debug, Clone, Default)]
struct Block {
    text: Box<str>,
    rows: Box<[Row]>,
    /// Where each field starts. It ends before the delimiter in front of the
    /// next, or with its record.
    fields: Box<[u32]>,
    /// The values that do not stand in the text as they are, such as those
    /// with doubled quotes, by field.
    decoded: Box<[(u32, Box<str>)]>,
    /// The formulas, by row of the block and column.
    formulas: Box<[(u32, u32)]>,
    /// The most fields of a record.
    cols: usize,
    /// The columns read as numbers, each when it is first asked for.
    numbers: OnceCell<Box<[Column]>>,
}

/// What [`Plain`] is of each cell of a column, in 8 bytes instead of 16:
/// numbers are finite, so the others are NaNs.
type Column = OnceCell<Box<[f64]>>;

const EMPTY: u64 = f64::NAN.to_bits() | 1;
const TEXT: u64 = f64::NAN.to_bits() | 2;
const FORMULA: u64 = f64::NAN.to_bits() | 3;

fn pack(p: Plain) -> f64 {
    match p {
        Plain::Num(v) => v,
        Plain::Empty => f64::from_bits(EMPTY),
        Plain::Text => f64::from_bits(TEXT),
        Plain::Formula => f64::from_bits(FORMULA),
    }
}

fn unpack(v: f64) -> Plain {
    if !v.is_nan() {
        return Plain::Num(v);
    }
    match v.to_bits() {
        EMPTY => Plain::Empty,
        FORMULA => Plain::Formula,
        _ => Plain::Text,
    }
}

impl Block {
    /// The fields of a row, by their number in the block.
    fn fields_of(&self, row: usize) -> Range<usize> {
        let end = match self.rows.get(row + 1) {
            Some(next) => next.first as usize,
            None => self.fields.len(),
        };
        self.rows[row].first as usize..end
    }

    /// Where a row ends with its line ending.
    fn next(&self, row: &Row) -> usize {
        let end = row.end as usize;
        let ending = match &self.text.as_bytes()[end..] {
            [b'\r', b'\n', ..] => 2,
            [b'\r' | b'\n', ..] => 1,
            _ => 0,
        };
        end + ending
    }

    fn records(&self, base: usize) -> impl DoubleEndedIterator<Item = Record<'_>> {
        (0..self.rows.len()).map(move |row| Record {
            block: self,
            row,
            base,
        })
    }

    fn column(&self, c: usize, comma: bool) -> Option<&[f64]> {
        let new = || (0..self.cols).map(|_| Column::new()).collect();
        let column = self.numbers.get_or_init(new).get(c)?;
        Some(column.get_or_init(|| {
            let read = |r: Record| pack(formula::plain(r.text(c), comma));
            self.records(0).map(read).collect()
        }))
    }
}

/// A record of a table.
#[derive(Clone, Copy)]
pub struct Record<'a> {
    block: &'a Block,
    row: usize,
    /// Where the block is in the text.
    base: usize,
}

impl<'a> Record<'a> {
    /// How many fields it has.
    pub fn len(&self) -> usize {
        self.block.fields_of(self.row).len()
    }

    /// Where field `c` is in the block.
    fn place(&self, c: usize) -> Option<(usize, Range<usize>)> {
        let fields = self.block.fields_of(self.row);
        let i = fields.start + c;
        if i >= fields.end {
            return None;
        }
        let end = if i + 1 < fields.end {
            // (a delimiter is one byte)
            self.block.fields[i + 1] as usize - 1
        } else {
            self.block.rows[self.row].end as usize
        };
        Some((i, self.block.fields[i] as usize..end))
    }

    /// The value of field `c`, quotes removed: empty when it has none.
    pub fn text(&self, c: usize) -> &'a str {
        let Some((i, r)) = self.place(c) else {
            return "";
        };
        let text = &self.block.text[r];
        if !text.starts_with('"') {
            return text;
        }
        let decoded = &self.block.decoded;
        match decoded.binary_search_by_key(&(i as u32), |d| d.0) {
            Ok(d) => &decoded[d].1,
            Err(_) => &text[1..text.len() - 1],
        }
    }

    /// Where field `c` is in the text, with its quotes.
    pub fn field(&self, c: usize) -> Option<Range<usize>> {
        let (_, r) = self.place(c)?;
        Some(self.base + r.start..self.base + r.end)
    }

    /// Whether field `c` is written in quotes.
    pub fn quoted(&self, c: usize) -> bool {
        self.place(c)
            .is_some_and(|(_, r)| self.block.text[r].starts_with('"'))
    }

    /// Where it is in the text, without its line ending.
    pub fn range(&self) -> Range<usize> {
        let row = &self.block.rows[self.row];
        self.base + row.start as usize..self.base + row.end as usize
    }

    /// Where it ends with its line ending.
    pub fn next(&self) -> usize {
        self.base + self.block.next(&self.block.rows[self.row])
    }

    /// As it stands in the text.
    pub fn source(&self) -> &'a str {
        let row = &self.block.rows[self.row];
        &self.block.text[row.start as usize..row.end as usize]
    }
}

/// What [`Parsed::update`] read again.
#[derive(Debug, Default)]
pub struct Touched {
    /// No record before this one changed.
    pub first: usize,
    /// The cells that have other values now; `None` when there are other
    /// records or columns too.
    pub cells: Option<Vec<At>>,
}

/// The fields of a CSV text.
#[derive(Debug, Default, Clone)]
pub struct Parsed {
    blocks: Vec<Block>,
    /// The first record of each block, then how many there are.
    firsts: Vec<usize>,
    /// Where each block is in the text, then how long that is.
    starts: Vec<usize>,
    /// The most fields of a record.
    pub cols: usize,
    delim: u8,
    blanks: bool,
    comma: bool,
}

impl Parsed {
    /// Parses `text` as RFC 4180 CSV with `delim` between fields: quoted
    /// fields may hold the delimiter, line breaks and doubled quotes. Blank
    /// lines are not records, unless `blanks` makes them records of one empty
    /// field.
    pub fn new(text: &(impl Text + ?Sized), delim: char, blanks: bool) -> Parsed {
        debug_assert!(delim.is_ascii());
        let mut out = Parsed {
            delim: delim as u8,
            blanks,
            ..Default::default()
        };
        let mut reader = Reader::new(text, 0, &out);
        while !reader.ended() {
            reader.step();
            if reader.size() >= BLOCK {
                out.blocks.push(reader.close());
            }
        }
        if reader.size() > 0 {
            out.blocks.push(reader.close());
        }
        out.index();
        out
    }

    fn index(&mut self) {
        let sums = |size: fn(&Block) -> usize| {
            let mut sum = 0;
            let mut all = Vec::with_capacity(self.blocks.len() + 1);
            all.push(0);
            all.extend(self.blocks.iter().map(|b| {
                sum += size(b);
                sum
            }));
            all
        };
        self.firsts = sums(|b| b.rows.len());
        self.starts = sums(|b| b.text.len());
        self.cols = self.blocks.iter().map(|b| b.cols).max().unwrap_or(0);
    }

    /// Reads what `edits` changed: byte ranges of the text before and of
    /// `text`, in order.
    pub fn update(
        &mut self,
        text: &(impl Text + ?Sized),
        edits: &[(Range<usize>, Range<usize>)],
    ) -> Touched {
        let count = self.blocks.len();
        let cols = self.cols;
        let mut old = std::mem::take(&mut self.blocks).into_iter();
        let mut new: Vec<Block> = Vec::with_capacity(count + 2);
        let mut touched = Touched {
            first: usize::MAX,
            cells: Some(Vec::new()),
        };
        // the old blocks before `from` are done, `next` is the next edit, and
        // what comes after those before it moved from `then` to `now`
        let (mut from, mut next) = (0, 0);
        let (mut then, mut now) = (0, 0);
        while let Some((before, _)) = edits.get(next) {
            // the block of the char before the edit: a line feed after a
            // carriage return belongs to the record before it
            let k = self.starts[..count].partition_point(|s| *s < before.start);
            let k = k.saturating_sub(1).max(from);
            new.extend(old.by_ref().take(k - from));
            let (first, begun) = (self.firsts[k], next);
            touched.first = touched.first.min(first);
            let mut reader = Reader::new(text, self.starts[k] - then + now, self);
            let fresh = new.len();
            let mut to = k;
            loop {
                let at = reader.position();
                while let Some((o, n)) = edits.get(next).filter(|(_, n)| n.start <= at) {
                    (then, now) = (o.end, n.end);
                    next += 1;
                }
                // from the start of an old block on it is all as it was; a
                // small rest takes the next block in
                let whole = reader.size() == 0 || reader.size() >= BLOCK / 4;
                if next > begun && at >= now && whole {
                    let at = at - now + then;
                    while to < count && self.starts[to] < at {
                        to += 1;
                    }
                    if to < count && self.starts[to] == at {
                        break;
                    }
                }
                if reader.ended() {
                    to = count;
                    break;
                }
                if reader.size() >= 2 * BLOCK {
                    new.push(reader.close());
                }
                reader.step();
            }
            if reader.size() > 0 {
                new.push(reader.close());
            }
            let gone: Vec<Block> = old.by_ref().take(to - k).collect();
            compare(&gone, &new[fresh..], first, &mut touched.cells);
            from = to;
        }
        new.extend(old);
        self.blocks = new;
        self.index();
        if self.cols != cols {
            touched.cells = None;
        }
        touched
    }

    /// Whether decimals are written `2,5`, for the numbers of the cells.
    pub fn set_comma(&mut self, comma: bool) {
        if std::mem::replace(&mut self.comma, comma) != comma {
            for b in &mut self.blocks {
                b.numbers = OnceCell::new();
            }
        }
    }

    pub fn comma(&self) -> bool {
        self.comma
    }

    /// How many records there are.
    pub fn len(&self) -> usize {
        self.firsts.last().copied().unwrap_or(0)
    }

    /// The length of the text, in bytes.
    pub fn size(&self) -> usize {
        self.starts.last().copied().unwrap_or(0)
    }

    /// About how much memory it takes.
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    pub fn weight(&self) -> usize {
        let numbers = |b: &Block| {
            let read = |all: &[Column]| all.iter().filter(|c| c.get().is_some()).count();
            b.numbers.get().map_or(0, |all| read(all)) * b.rows.len() * 8
        };
        self.blocks
            .iter()
            .map(|b| b.text.len() + b.rows.len() * 12 + b.fields.len() * 4 + numbers(b))
            .sum()
    }

    /// The block of record `r`, and its row there.
    fn block(&self, r: usize) -> Option<(usize, usize)> {
        if r >= self.len() {
            return None;
        }
        let b = self.firsts.partition_point(|f| *f <= r) - 1;
        Some((b, r - self.firsts[b]))
    }

    pub fn record(&self, r: usize) -> Option<Record<'_>> {
        let (b, row) = self.block(r)?;
        Some(Record {
            block: &self.blocks[b],
            row,
            base: self.starts[b],
        })
    }

    pub fn records(&self) -> impl DoubleEndedIterator<Item = Record<'_>> {
        let blocks = self.blocks.iter().zip(&self.starts);
        blocks.flat_map(|(b, base)| b.records(*base))
    }

    /// The value of a cell, empty when there is none.
    pub fn text(&self, r: usize, c: usize) -> &str {
        self.record(r).map_or("", |rec| rec.text(c))
    }

    pub fn number(&self, r: usize, c: usize) -> Option<f64> {
        match self.plain(r, c) {
            Plain::Num(v) => Some(v),
            _ => None,
        }
    }

    /// The values of all records.
    pub fn values(&self) -> Vec<Vec<String>> {
        self.records()
            .map(|r| (0..r.len()).map(|c| r.text(c).to_string()).collect())
            .collect()
    }

    /// The record that byte `at` of the text is in or before, and its field.
    pub fn at(&self, at: usize) -> Option<At> {
        let last = self.len().checked_sub(1)?;
        let b = self.starts[1..].partition_point(|s| *s <= at);
        let r = match self.blocks.get(b) {
            Some(block) => {
                let at = at - self.starts[b];
                let before = block.rows.partition_point(|row| block.next(row) <= at);
                (self.firsts[b] + before).min(last)
            }
            None => last,
        };
        let record = self.record(r)?;
        let before = |c: &usize| record.field(*c).is_some_and(|f| f.end < at);
        let c = (0..record.len()).take_while(before).count();
        Some((r, c.min(record.len().saturating_sub(1))))
    }

    /// Whether the text ends with a line ending.
    pub fn closed(&self) -> bool {
        let last = self.blocks.last();
        last.is_some_and(|b| b.text.ends_with(['\n', '\r']))
    }

    /// Whether it was read from `text`.
    pub fn is_of(&self, text: &str) -> bool {
        let mut rest = text;
        let all = self.blocks.iter().all(|b| {
            let after = rest.strip_prefix(&*b.text);
            rest = after.unwrap_or(rest);
            after.is_some()
        });
        all && rest.is_empty()
    }
}

/// Adds the cells that differ between the blocks `old` and `new`, the first
/// record of which is `first`; `None` when there are other records.
fn compare<'a>(old: &'a [Block], new: &'a [Block], first: usize, cells: &mut Option<Vec<At>>) {
    let count = |all: &[Block]| all.iter().map(|b| b.rows.len()).sum::<usize>();
    if count(old) != count(new) {
        *cells = None;
    }
    let Some(cells) = cells else { return };
    let records = |all: &'a [Block]| all.iter().flat_map(|b| b.records(0));
    for (i, (a, b)) in records(old).zip(records(new)).enumerate() {
        if a.source() != b.source() {
            let other = (0..a.len().max(b.len())).filter(|c| a.text(*c) != b.text(*c));
            cells.extend(other.map(|c| (first + i, c)));
        }
    }
}

impl Cells for Parsed {
    fn rows(&self) -> usize {
        self.len()
    }

    fn cols(&self) -> usize {
        self.cols
    }

    fn text(&self, r: usize, c: usize) -> &str {
        Parsed::text(self, r, c)
    }

    fn plain(&self, r: usize, c: usize) -> Plain {
        let cell = self.block(r).and_then(|(b, row)| {
            let column = self.blocks[b].column(c, self.comma)?;
            Some(unpack(column[row]))
        });
        cell.unwrap_or(Plain::Empty)
    }

    fn column(
        &self,
        c: usize,
        rows: Range<usize>,
        f: &mut dyn FnMut(usize, Plain) -> Res<()>,
    ) -> Res<()> {
        let mut r = rows.start;
        while let Some((b, row)) = self.block(r).filter(|_| r < rows.end) {
            let count = (self.firsts[b + 1] - r).min(rows.end - r);
            match self.blocks[b].column(c, self.comma) {
                Some(column) => {
                    for (i, v) in column[row..row + count].iter().enumerate() {
                        f(r + i, unpack(*v))?;
                    }
                }
                None => (r..r + count).try_for_each(|r| f(r, Plain::Empty))?,
            }
            r += count;
        }
        Ok(())
    }

    fn formulas(&self) -> Vec<At> {
        let of = |(b, first): (&Block, &usize)| {
            let first = *first;
            let at = move |(r, c): &(u32, u32)| (first + *r as usize, *c as usize);
            b.formulas.iter().map(at).collect::<Vec<_>>()
        };
        self.blocks.iter().zip(&self.firsts).flat_map(of).collect()
    }
}

/// Reads a text from the start of a record on, into blocks.
struct Reader<'a, T: Text + ?Sized> {
    text: &'a T,
    delim: u8,
    blanks: bool,
    /// The part of the text that is read, and where it is.
    buf: String,
    base: usize,
    /// Where the block begins, and the next record, in `buf`.
    block: usize,
    at: usize,
    rows: Vec<Row>,
    fields: Vec<u32>,
    decoded: Vec<(u32, Box<str>)>,
    formulas: Vec<(u32, u32)>,
    cols: usize,
}

impl<'a, T: Text + ?Sized> Reader<'a, T> {
    fn new(text: &'a T, from: usize, of: &Parsed) -> Self {
        Reader {
            text,
            delim: of.delim,
            blanks: of.blanks,
            buf: String::new(),
            base: from,
            block: 0,
            at: 0,
            rows: Vec::new(),
            fields: Vec::new(),
            decoded: Vec::new(),
            formulas: Vec::new(),
            cols: 0,
        }
    }

    /// Where the next record is in the text.
    fn position(&self) -> usize {
        self.base + self.at
    }

    fn ended(&self) -> bool {
        self.position() >= self.text.len()
    }

    /// The length of the block so far.
    fn size(&self) -> usize {
        self.at - self.block
    }

    fn close(&mut self) -> Block {
        let block = Block {
            text: self.buf[self.block..self.at].into(),
            rows: self.rows.as_slice().into(),
            fields: self.fields.as_slice().into(),
            decoded: std::mem::take(&mut self.decoded).into(),
            formulas: self.formulas.as_slice().into(),
            cols: std::mem::take(&mut self.cols),
            numbers: OnceCell::new(),
        };
        self.rows.clear();
        self.fields.clear();
        self.formulas.clear();
        self.block = self.at;
        block
    }

    /// Reads a record, or a blank line.
    fn step(&mut self) {
        let (fields, decoded, formulas) =
            (self.fields.len(), self.decoded.len(), self.formulas.len());
        loop {
            let last = self.base + self.buf.len() >= self.text.len();
            let read = self.record(last);
            if read != Some(true) {
                self.fields.truncate(fields);
                self.decoded.truncate(decoded);
                self.formulas.truncate(formulas);
            }
            if read.is_some() {
                return;
            }
            // a record of many megabytes is not begun again too often
            let more = READ.max(self.buf.len() - self.at);
            self.buf.drain(..self.block);
            self.base += self.block;
            self.at -= self.block;
            self.block = 0;
            let from = self.base + self.buf.len();
            self.text.read(from, more, &mut self.buf);
        }
    }

    /// Reads a record as far as `buf` goes. `None` when it may go on after
    /// that (`last`: the text ends there), and whether it is one.
    fn record(&mut self, last: bool) -> Option<bool> {
        let b = self.buf.as_bytes();
        let n = b.len();
        let start = self.at;
        let first = self.fields.len();
        let mut i = start;
        loop {
            let f = i;
            let field = self.fields.len() as u32;
            self.fields.push((f - self.block) as u32);
            let mut value = f;
            // the value is the text between the quotes
            let mut plain = true;
            if b.get(i) == Some(&b'"') {
                i += 1;
                value += 1;
                let mut closed = false;
                while let Some(k) = memchr::memchr(b'"', &b[i..]) {
                    i += k + 1;
                    match b.get(i) {
                        Some(b'"') => {
                            plain = false;
                            i += 1;
                        }
                        None if !last => return None,
                        _ => {
                            closed = true;
                            break;
                        }
                    }
                }
                if !closed {
                    if !last {
                        return None;
                    }
                    i = n;
                }
                plain &= closed && b.get(i).is_none_or(|c| self.ends_field(*c));
            }
            // unquoted text, or what follows a closing quote
            while i < n && !self.ends_field(b[i]) {
                i += 1;
            }
            if i == n && !last {
                return None;
            }
            let formula = if plain {
                let end = i - (value - f);
                formula::is_formula(&self.buf[value..end])
            } else {
                let v = decoded(&self.buf[f..i]);
                let formula = formula::is_formula(&v);
                self.decoded.push((field, v.into()));
                formula
            };
            if formula {
                let c = field - first as u32;
                self.formulas.push((self.rows.len() as u32, c));
            }
            if b.get(i) != Some(&self.delim) {
                break;
            }
            i += 1;
        }
        let end = i;
        if b.get(i) == Some(&b'\r') {
            i += 1;
            if i == n && !last {
                return None;
            }
        }
        if b.get(i) == Some(&b'\n') {
            i += 1;
        }
        self.at = i;
        if end == start && !self.blanks {
            return Some(false);
        }
        self.cols = self.cols.max(self.fields.len() - first);
        self.rows.push(Row {
            start: (start - self.block) as u32,
            end: (end - self.block) as u32,
            first: first as u32,
        });
        Some(true)
    }

    fn ends_field(&self, c: u8) -> bool {
        c == self.delim || c == b'\n' || c == b'\r'
    }
}

/// The value of a field written in quotes, with what follows them.
fn decoded(field: &str) -> String {
    let mut out = String::with_capacity(field.len());
    let mut rest = &field[1..];
    while let Some(k) = rest.find('"') {
        out.push_str(&rest[..k]);
        rest = &rest[k + 1..];
        match rest.strip_prefix('"') {
            Some(after) => {
                out.push('"');
                rest = after;
            }
            None => break,
        }
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    type Field = (Range<usize>, String, bool);

    /// The same, a char at a time.
    fn slowly(text: &str, delim: char, blanks: bool) -> Vec<(Range<usize>, usize, Vec<Field>)> {
        let chars: Vec<(usize, char)> = text.char_indices().collect();
        let at = |i: usize| chars.get(i).map(|c| c.1);
        let place = |i: usize| chars.get(i).map_or(text.len(), |c| c.0);
        let ends = |c: char| c == delim || c == '\n' || c == '\r';
        let mut out = Vec::new();
        let mut i = 0;
        while i < chars.len() {
            let start = i;
            let mut fields = Vec::new();
            loop {
                let f = i;
                let mut v = String::new();
                if at(i) == Some('"') {
                    i += 1;
                    while let Some(c) = at(i) {
                        i += 1;
                        if c == '"' {
                            if at(i) != Some('"') {
                                break;
                            }
                            i += 1;
                        }
                        v.push(c);
                    }
                }
                while let Some(c) = at(i).filter(|c| !ends(*c)) {
                    v.push(c);
                    i += 1;
                }
                fields.push((place(f)..place(i), v, at(f) == Some('"')));
                if at(i) != Some(delim) {
                    break;
                }
                i += 1;
            }
            let end = i;
            i += usize::from(at(i) == Some('\r'));
            i += usize::from(at(i) == Some('\n'));
            if end > start || blanks {
                out.push((place(start)..place(end), place(i), fields));
            }
        }
        out
    }

    fn check(p: &Parsed, text: &str, delim: char, blanks: bool) {
        let all = slowly(text, delim, blanks);
        assert_eq!(p.len(), all.len(), "{text:?}");
        assert!(p.size() == text.len() && p.is_of(text));
        assert_eq!(p.cols, all.iter().map(|r| r.2.len()).max().unwrap_or(0));
        let values = all.iter().map(|r| r.2.iter().enumerate()).enumerate();
        let formulas = values.flat_map(|(r, fields)| {
            let found = fields.filter(|(_, f)| formula::is_formula(&f.1));
            found.map(move |(c, _)| (r, c))
        });
        assert_eq!(p.formulas(), formulas.collect::<Vec<At>>());
        for (i, (range, next, fields)) in all.iter().enumerate() {
            let r = p.record(i).unwrap();
            assert_eq!(
                (r.range(), r.next(), r.len()),
                (range.clone(), *next, fields.len())
            );
            assert_eq!(r.source(), &text[range.clone()]);
            for (c, (range, v, quoted)) in fields.iter().enumerate() {
                assert_eq!(r.text(c), v, "{text:?}");
                assert_eq!(r.field(c), Some(range.clone()));
                assert_eq!(r.quoted(c), *quoted);
                assert_eq!(p.plain(i, c), formula::plain(v, false));
            }
        }
    }

    struct Random(u64);

    impl Random {
        fn below(&mut self, n: usize) -> usize {
            self.0 = self
                .0
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            (self.0 >> 33) as usize % n
        }

        fn text(&mut self, parts: usize) -> String {
            const PARTS: [&str; 14] = [
                "a", "12.5", ",", ",", ",", "\n", "\n", "\r\n", "\r", "\"", "\"\"", "=A1", "é", " ",
            ];
            (0..parts).map(|_| PARTS[self.below(PARTS.len())]).collect()
        }
    }

    #[test]
    fn reads_as_before() {
        let mut random = Random(1);
        for i in 0..4000 {
            let parts = random.below(30);
            let text = random.text(parts);
            let blanks = i % 2 == 0;
            check(&Parsed::new(text.as_str(), ',', blanks), &text, ',', blanks);
        }
    }

    /// A record over the end of what is read at a time, and a quote that is
    /// never closed.
    #[test]
    fn reads_long_records() {
        for long in [READ - 3, READ - 2, READ - 1, READ, 5 * READ] {
            let field = "é".repeat(long / 2);
            for end in ["\r\n", "\n", "\"\"x\"\r\n", "\",b\n", "", "\""] {
                let text = format!("a,\"{field}{end}1,2\n");
                check(&Parsed::new(text.as_str(), ',', false), &text, ',', false);
                let text = format!("a,{field}{end}1,2\n3");
                check(&Parsed::new(text.as_str(), ',', false), &text, ',', false);
            }
        }
    }

    #[test]
    fn reads_only_what_changed() {
        let mut random = Random(5);
        for round in 0..30 {
            let blanks = round % 5 == 0;
            let mut doc = Document::new();
            let rows = random.below(3000);
            let line = |i: usize| format!("{i},Name {i},\"a, {i}\",=A{i}\n");
            let text: String = (0..rows).map(line).collect();
            doc.insert(&text);
            let mut p = Parsed::new(&doc, ',', blanks);
            let mut then = doc.text_state();
            for _ in 0..12 {
                match random.below(6) {
                    0 => {
                        doc.undo();
                    }
                    1 => {
                        doc.redo();
                    }
                    _ => {
                        let text = doc.text();
                        let mut places: Vec<usize> = (0..2 * (1 + random.below(4)))
                            .map(|_| random.below(text.len() + 1))
                            .collect();
                        if random.below(2) == 0 {
                            // near each other
                            let from = places[0];
                            let near = |p: &mut usize| *p = (from + *p % 60).min(text.len());
                            places.iter_mut().for_each(near);
                        }
                        let whole = |p: &mut usize| {
                            *p = (0..=*p).rfind(|p| text.is_char_boundary(*p)).unwrap()
                        };
                        places.iter_mut().for_each(whole);
                        places.sort_unstable();
                        places.dedup();
                        let edits: Vec<_> = places
                            .chunks_exact(2)
                            .map(|p| {
                                let end = if random.below(3) == 0 { p[1] } else { p[0] };
                                let parts = random.below(6);
                                (p[0]..end, random.text(parts))
                            })
                            .collect();
                        doc.replace_many(&edits);
                    }
                }
                let before = p.values();
                let Some(edits) = doc.edits_since(&then) else {
                    panic!("these edits are known");
                };
                let touched = p.update(&doc, &edits);
                then = doc.text_state();
                check(&p, &doc.text(), ',', blanks);
                let now = p.values();
                let same = before.iter().zip(&now).take_while(|(a, b)| a == b).count();
                assert!(touched.first <= same || before == now);
                if let Some(cells) = touched.cells {
                    let at =
                        |v: &[Vec<String>], (r, c): At| v[r].get(c).cloned().unwrap_or_default();
                    assert_eq!(before.len(), now.len());
                    let all = (0..now.len()).flat_map(|r| (0..p.cols).map(move |c| (r, c)));
                    let other = all.filter(|cell| at(&before, *cell) != at(&now, *cell));
                    assert_eq!(cells, other.collect::<Vec<At>>());
                }
            }
        }
    }

    /// Typing in one place again and again leaves no more blocks than needed,
    /// and reads no more than one or two.
    #[test]
    fn blocks_stay_large() {
        let mut text: String = (0..60_000).map(|i| format!("{i},abc,def\n")).collect();
        let mut p = Parsed::new(text.as_str(), ',', false);
        let count = p.blocks.len();
        for i in 0..600 {
            let at = 100_000;
            let at = at + text[at..].find('\n').unwrap() + 1;
            let line = format!("{i},\"some, more\",{}\n", "x".repeat(i % 90));
            text.insert_str(at, &line);
            let first = p.firsts[p.starts.partition_point(|s| *s < at) - 1];
            let touched = p.update(text.as_str(), &[(at..at, at..at + line.len())]);
            assert_eq!(touched.first, first);
        }
        check(&p, &text, ',', false);
        assert!(
            p.blocks.len() < count + 8,
            "{} from {count}",
            p.blocks.len()
        );
        let records = p.len();
        let end = p.record(records - 2).unwrap().range().start;
        p.update(&text[..0], &[(0..text.len(), 0..0)]);
        assert_eq!((p.len(), p.size()), (0, 0));
        p.update(&text[..end], &[(0..0, 0..end)]);
        assert_eq!(p.len(), records - 2);
    }

    #[test]
    fn finds_the_cell_at_a_place() {
        let text = "\nab,c\n\n\"d\",\r\nlast\n\n";
        let p = Parsed::new(text, ',', false);
        let at: Vec<At> = (0..=text.len()).map(|i| p.at(i).unwrap()).collect();
        let (a, b, c, d, e) = ((0, 0), (0, 1), (1, 0), (1, 1), (2, 0));
        assert_eq!(
            at,
            [a, a, a, a, b, b, c, c, c, c, c, d, d, e, e, e, e, e, e, e],
            "{at:?}"
        );
        assert_eq!(Parsed::new("", ',', false).at(0), None);
    }
}
