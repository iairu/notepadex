//! Reads a log file and follows it as it grows, as `tail -F` does.
//!
//! A log is rotated by renaming it and starting a new one, or by copying
//! it and emptying it. Either way the file under its name is no longer the
//! one that was read: it is shorter, or does not hold the bytes that were
//! read at its start and just before the place reading stopped. That is
//! compared rather than an inode, which Windows and network drives do not
//! have. The lines written to the old file after it was last read are taken
//! from where it was moved to, so none are missed.

use crate::model::Batch;
use crate::parse::{self, Parser};
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// The most of a log that is read at the start: its end.
pub const MAX_READ: u64 = 256 << 20;
/// The most that is read at once afterwards.
const MAX_STEP: u64 = 32 << 20;
/// Bytes compared to tell whether a file is the one read before.
const MARK: usize = 256;
/// A line without end is cut here.
const MAX_LINE: usize = 1 << 20;

/// What happened to a log.
#[derive(Debug, Clone)]
pub enum Event {
    /// The first read is done; the size in bytes of what was left out at
    /// the start.
    Loaded { skipped: u64 },
    /// New lines. When `replace_last`, the first of them is the last line
    /// sent before, which was not complete.
    Lines { batch: Batch, replace_last: bool },
    /// The file was started again; lines from here on are of the new one.
    Rotated,
    /// The file is gone (or cannot be read: why).
    Missing(String),
    /// It is there again.
    Back,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Charset {
    /// UTF-8, or for lines that are not, the ANSI code page.
    Bytes,
    Utf16Le,
    Utf16Be,
}

/// Follows one log file.
pub struct Tail {
    path: PathBuf,
    /// Older files of the log, read before it (the oldest first).
    history: Vec<PathBuf>,
    zone: i64,
    /// How much of the file was read.
    offset: u64,
    head: Vec<u8>,
    /// The bytes before `offset`.
    last: Vec<u8>,
    /// The start of a line whose end was not written yet.
    pending: Vec<u8>,
    pending_shown: bool,
    charset: Charset,
    parser: Parser,
    size: Option<(u64, Option<SystemTime>)>,
    missing: bool,
    started: bool,
}

fn seconds(t: SystemTime) -> i64 {
    t.duration_since(SystemTime::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

impl Tail {
    /// `zone` is the local time zone in seconds east of UTC.
    pub fn new(path: PathBuf, history: Vec<PathBuf>, zone: i64) -> Tail {
        Tail {
            path,
            history,
            zone,
            offset: 0,
            head: Vec::new(),
            last: Vec::new(),
            pending: Vec::new(),
            pending_shown: false,
            charset: Charset::Bytes,
            parser: Parser::new(0, zone),
            size: None,
            missing: false,
            started: false,
        }
    }

    /// Looks at the file. Returns whether there is more to read at once.
    pub fn poll(&mut self, out: &mut Vec<Event>) -> bool {
        if !self.started {
            self.started = true;
            self.load(out);
            return false;
        }
        let opened = File::open(&self.path).and_then(|f| f.metadata().map(|m| (f, m)));
        let (mut file, meta) = match opened {
            Ok(f) => f,
            Err(e) => {
                self.gone(&e, out);
                return false;
            }
        };
        if std::mem::take(&mut self.missing) {
            out.push(Event::Back);
        }
        let size = (meta.len(), meta.modified().ok());
        if self.size == Some(size) {
            self.show_pending(out);
            return false;
        }
        self.size = Some(size);
        if !self.is_same(&mut file, meta.len()) {
            self.rotate(out);
            self.parser = Parser::new(size.1.map_or(0, seconds), self.zone);
        }
        let more = self.read(&mut file, MAX_STEP, out);
        if more {
            self.size = None;
        }
        more
    }

    fn gone(&mut self, e: &std::io::Error, out: &mut Vec<Event>) {
        if !self.missing {
            self.missing = true;
            self.size = None;
            out.push(Event::Missing(e.to_string()));
        }
    }

    /// The first read: the older files and the end of the log.
    fn load(&mut self, out: &mut Vec<Event>) {
        let len = std::fs::metadata(&self.path).map_or(0, |m| m.len());
        // the older files as far as they fit, the newest first
        let mut left = MAX_READ.saturating_sub(len);
        let mut skipped = 0;
        let mut older = Vec::new();
        for p in self.history.iter().rev() {
            let Ok(modified) = std::fs::metadata(p).and_then(|m| m.modified()) else {
                continue;
            };
            let size = unpacked_size(p);
            if size > left || skipped > 0 {
                skipped += size;
                continue;
            }
            if let Ok(bytes) = read_whole(p, left) {
                left = left.saturating_sub(bytes.len() as u64);
                older.push((bytes, modified));
            }
        }
        for (bytes, modified) in older.into_iter().rev() {
            self.restart();
            self.parser = Parser::new(seconds(modified), self.zone);
            self.charset = charset(&bytes);
            self.feed_first(&bytes, false, out);
        }
        self.restart();
        match File::open(&self.path).and_then(|f| f.metadata().map(|m| (f, m))) {
            Ok((mut file, meta)) => {
                let len = meta.len();
                self.size = Some((len, meta.modified().ok()));
                self.parser = Parser::new(meta.modified().map_or(0, seconds), self.zone);
                let mut start = [0u8; MARK];
                let n = read_up_to(&mut file, &mut start);
                self.head = start[..n].to_vec();
                self.charset = charset(&self.head);
                let from = len.saturating_sub(MAX_READ) & !1;
                skipped += from;
                let mut bytes = Vec::new();
                let read = file
                    .seek(SeekFrom::Start(from))
                    .and_then(|_| (&mut file).take(MAX_READ + 1).read_to_end(&mut bytes));
                match read {
                    Ok(n) => {
                        self.offset = from + n as u64;
                        self.remember(&bytes);
                        self.feed_first(&bytes, from > 0, out);
                    }
                    Err(e) => self.gone(&e, out),
                }
            }
            Err(e) => self.gone(&e, out),
        }
        out.push(Event::Loaded { skipped });
    }

    /// Forgets the file that was read, for the next one.
    fn restart(&mut self) {
        self.offset = 0;
        self.head.clear();
        self.last.clear();
        self.pending.clear();
        self.pending_shown = false;
        self.charset = Charset::Bytes;
    }

    /// Whether `file`, of `len` bytes, is the one that was read up to
    /// `offset`.
    fn is_same(&self, file: &mut File, len: u64) -> bool {
        if len < self.offset {
            return false;
        }
        let mut buf = [0u8; MARK];
        let mut holds = |at: u64, bytes: &[u8]| {
            let buf = &mut buf[..bytes.len()];
            file.seek(SeekFrom::Start(at)).is_ok()
                && read_up_to(file, buf) == bytes.len()
                && buf == bytes
        };
        holds(0, &self.head) && holds(self.offset - self.last.len() as u64, &self.last)
    }

    /// Another file has the log's name: reads the rest of the old one where
    /// it went, and starts again.
    fn rotate(&mut self, out: &mut Vec<Event>) {
        for old in rotated_files(&self.path).iter().rev().take(20) {
            if is_gz(old) {
                // compressed at once
                if unpacked_size(old) < self.offset || unpacked_size(old) > MAX_READ {
                    continue;
                }
                let Ok(bytes) = read_whole(old, MAX_READ) else {
                    continue;
                };
                let at = self.offset as usize;
                if bytes.len() >= at
                    && bytes.starts_with(&self.head)
                    && bytes[..at].ends_with(&self.last)
                {
                    self.feed(&bytes[at..], out);
                    break;
                }
                continue;
            }
            let Ok(mut file) = File::open(old) else {
                continue;
            };
            let len = file.metadata().map_or(0, |m| m.len());
            if self.offset > 0 && self.is_same(&mut file, len) {
                while self.read(&mut file, MAX_STEP, out) {}
                break;
            }
        }
        self.show_pending(out);
        self.restart();
        out.push(Event::Rotated);
    }

    /// Reads on from `offset`, at most `max` bytes. Returns whether there
    /// is more.
    fn read(&mut self, file: &mut File, max: u64, out: &mut Vec<Event>) -> bool {
        let mut bytes = Vec::new();
        let read = file
            .seek(SeekFrom::Start(self.offset))
            .and_then(|_| file.take(max).read_to_end(&mut bytes));
        // what was read before an error counts
        let failed = read.is_err();
        if bytes.is_empty() {
            return false;
        }
        if self.offset == 0 {
            self.charset = charset(&bytes);
        }
        if self.head.len() < MARK && self.offset == self.head.len() as u64 {
            let n = (MARK - self.head.len()).min(bytes.len());
            self.head.extend_from_slice(&bytes[..n]);
        }
        self.offset += bytes.len() as u64;
        self.remember(&bytes);
        self.feed(&bytes, out);
        !failed && bytes.len() as u64 == max
    }

    fn remember(&mut self, bytes: &[u8]) {
        self.last
            .extend_from_slice(&bytes[bytes.len().saturating_sub(MARK)..]);
        let extra = self.last.len().saturating_sub(MARK);
        self.last.drain(..extra);
    }

    /// The lines of a whole file (or its end: `cut` when it begins inside a
    /// line), with the days of times without a date set right.
    fn feed_first(&mut self, bytes: &[u8], cut: bool, out: &mut Vec<Event>) {
        let mut undated = Vec::new();
        let mut batch = self.split(bytes, Some(&mut undated));
        if !self.pending.is_empty() {
            let line = self.decode(&self.pending);
            let time = self.parser.time(&line);
            if time.is_some_and(|t| !t.1) {
                undated.push(batch.lines.len());
            }
            batch.push(&line, time.map(|t| t.0), parse::level(&line));
            self.pending_shown = true;
        }
        let back = self.parser.settle();
        if back != 0 {
            for i in undated {
                if let Some(t) = &mut batch.lines[i].time {
                    *t += back;
                }
            }
        }
        if cut && batch.lines.len() > 1 {
            // the rest of a line that began before
            let n = batch.lines[0].end;
            batch.text.drain(..n);
            batch.lines.remove(0);
            for l in &mut batch.lines {
                l.end -= n;
            }
        }
        if !batch.lines.is_empty() {
            out.push(Event::Lines {
                batch,
                replace_last: false,
            });
        }
    }

    fn feed(&mut self, bytes: &[u8], out: &mut Vec<Event>) {
        let shown = self.pending_shown;
        let batch = self.split(bytes, None);
        if !batch.lines.is_empty() {
            self.pending_shown = false;
            out.push(Event::Lines {
                batch,
                replace_last: shown,
            });
        }
    }

    /// Nothing was written for a while: a last line without its end is
    /// shown as it is.
    fn show_pending(&mut self, out: &mut Vec<Event>) {
        if self.pending.is_empty() || self.pending_shown {
            return;
        }
        let line = self.decode(&self.pending);
        let mut batch = Batch::default();
        batch.push(
            &line,
            self.parser.time(&line).map(|t| t.0),
            parse::level(&line),
        );
        out.push(Event::Lines {
            batch,
            replace_last: false,
        });
        self.pending_shown = true;
    }

    /// The complete lines of the pending bytes and `bytes`; the rest stays
    /// pending. The lines with a time but no date go to `undated`.
    fn split(&mut self, bytes: &[u8], mut undated: Option<&mut Vec<usize>>) -> Batch {
        let mut joined;
        let data: &[u8] = if self.pending.is_empty() {
            bytes
        } else {
            joined = std::mem::take(&mut self.pending);
            joined.extend_from_slice(bytes);
            &joined
        };
        let mut batch = Batch::default();
        batch.text.reserve(data.len());
        let mut at = 0;
        while at < data.len() {
            let (end, next) = match self.line_end(&data[at..]) {
                Some((e, n)) => (at + e, at + n),
                None if data.len() - at > MAX_LINE => (at + MAX_LINE, at + MAX_LINE),
                None => break,
            };
            let line = self.decode(&data[at..end]);
            at = next;
            let time = self.parser.time(&line);
            if let (Some(u), Some((_, false))) = (undated.as_deref_mut(), time) {
                u.push(batch.lines.len());
            }
            batch.push(&line, time.map(|t| t.0), parse::level(&line));
        }
        self.pending = data[at..].to_vec();
        batch
    }

    /// Where the first line of `b` ends, and where the next one begins.
    fn line_end(&self, b: &[u8]) -> Option<(usize, usize)> {
        let unit: [u8; 2] = match self.charset {
            Charset::Bytes => {
                let i = b.iter().position(|c| *c == b'\n')?;
                return Some((i, i + 1));
            }
            Charset::Utf16Le => [b'\n', 0],
            Charset::Utf16Be => [0, b'\n'],
        };
        let i = b.as_chunks::<2>().0.iter().position(|c| *c == unit)?;
        Some((i * 2, i * 2 + 2))
    }

    fn decode(&self, b: &[u8]) -> String {
        let text = match self.charset {
            Charset::Bytes => {
                // an emptied log whose writer went on where it was begins
                // with zeros
                let zeros = b.iter().take_while(|c| **c == 0).count();
                match std::str::from_utf8(&b[zeros..]) {
                    Ok(t) => t.to_string(),
                    // the start of a line not written to its end
                    Err(e) if e.error_len().is_none() => {
                        String::from_utf8_lossy(&b[zeros..]).into_owned()
                    }
                    Err(_) => nex_core::decode_code_page(&b[zeros..], nex_core::ansi_code_page()),
                }
            }
            c => {
                let units = b.as_chunks::<2>().0.iter().map(|p| match c {
                    Charset::Utf16Le => u16::from_le_bytes(*p),
                    _ => u16::from_be_bytes(*p),
                });
                char::decode_utf16(units)
                    .map(|c| c.unwrap_or(char::REPLACEMENT_CHARACTER))
                    .collect()
            }
        };
        clean(text)
    }
}

/// A line without its carriage return, byte order mark and terminal
/// colours.
fn clean(mut text: String) -> String {
    while text.ends_with('\r') {
        text.pop();
    }
    if text.starts_with('\u{feff}') {
        text.drain(..'\u{feff}'.len_utf8());
    }
    if !text.contains('\u{1b}') {
        return text;
    }
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '\u{1b}' {
            out.push(c);
        } else if chars.next_if_eq(&'[').is_some() {
            // up to the letter that ends the sequence
            for c in chars.by_ref() {
                if ('@'..='~').contains(&c) {
                    break;
                }
            }
        }
    }
    out
}

fn charset(start: &[u8]) -> Charset {
    match start {
        [0xFF, 0xFE, ..] => Charset::Utf16Le,
        [0xFE, 0xFF, ..] => Charset::Utf16Be,
        _ => Charset::Bytes,
    }
}

/// Reads until `buf` is full or the file ends.
fn read_up_to(file: &mut File, buf: &mut [u8]) -> usize {
    let mut n = 0;
    while n < buf.len() {
        match file.read(&mut buf[n..]) {
            Ok(0) | Err(_) => break,
            Ok(m) => n += m,
        }
    }
    n
}

/// The lines of a text (a document that is not a file), parsed.
pub fn parse_text(text: &str, modified: i64, zone: i64) -> Batch {
    let mut tail = Tail::new(PathBuf::new(), Vec::new(), zone);
    tail.parser = Parser::new(modified, zone);
    let mut out = Vec::new();
    tail.feed_first(text.as_bytes(), false, &mut out);
    match out.pop() {
        Some(Event::Lines { batch, .. }) => batch,
        _ => Batch::default(),
    }
}

// ----- the older files of a log --------------------------------------------------

fn is_gz(path: &Path) -> bool {
    path.extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("gz"))
}

/// The part a rotation adds to a name: a number, a date, or both.
fn is_tag(t: &str) -> bool {
    matches!(t, "old" | "bak" | "prev" | "previous")
        || t.contains(|c: char| c.is_ascii_digit())
            && t.chars()
                .all(|c| c.is_ascii_digit() || matches!(c, '-' | '_' | '.' | 'T' | 'Z'))
}

const SEPARATORS: [char; 3] = ['.', '-', '_'];

/// Whether `other` is a rotated file of the log `name`: `app.log.1`,
/// `app.log-20261222.gz`, `app.1.log`, `app-2026-12-22.log`. For a log with
/// the date in its own name, those of the other days.
pub fn is_rotated_name(name: &str, other: &str) -> bool {
    if name == other {
        return false;
    }
    let other = other
        .strip_suffix(".gz")
        .or_else(|| other.strip_suffix(".GZ"))
        .unwrap_or(other);
    let tagged = |rest: &str| rest.strip_prefix(SEPARATORS).is_some_and(is_tag);
    if name != other && other.strip_prefix(name).is_some_and(tagged) {
        return true;
    }
    let Some((stem, ext)) = name.rsplit_once('.') else {
        return false;
    };
    let Some(other_stem) = other.strip_suffix(ext).and_then(|o| o.strip_suffix('.')) else {
        return false;
    };
    if other_stem.strip_prefix(stem).is_some_and(tagged) {
        return true;
    }
    // app-2026-12-22.log: the name up to its date
    let base = stem.trim_end_matches(|c: char| c.is_ascii_digit() || SEPARATORS.contains(&c));
    let digits = |t: &str| t.chars().filter(char::is_ascii_digit).count();
    !base.is_empty()
        && stem != other_stem
        && digits(&stem[base.len()..]) >= 8
        && tagged(&stem[base.len()..])
        && other_stem
            .strip_prefix(base)
            .is_some_and(|rest| tagged(rest) && digits(rest) >= 8)
}

/// The rotated files of the log at `path`, the oldest first.
pub fn rotated_files(path: &Path) -> Vec<PathBuf> {
    let (Some(dir), Some(name)) = (path.parent(), path.file_name().and_then(|n| n.to_str())) else {
        return Vec::new();
    };
    let dir = if dir.as_os_str().is_empty() {
        Path::new(".")
    } else {
        dir
    };
    let mut found: Vec<(Option<SystemTime>, std::cmp::Reverse<u64>, PathBuf)> =
        std::fs::read_dir(dir)
            .into_iter()
            .flatten()
            .flatten()
            .filter(|e| {
                e.file_name()
                    .to_str()
                    .is_some_and(|n| is_rotated_name(name, n))
            })
            .filter_map(|e| {
                let meta = e.metadata().ok().filter(|m| m.is_file())?;
                // app.log.2 is older than app.log.1
                let file = e.file_name().to_string_lossy().into_owned();
                let number = file
                    .trim_end_matches(".gz")
                    .rsplit(SEPARATORS)
                    .find_map(|p| p.parse().ok())
                    .unwrap_or(0);
                Some((meta.modified().ok(), std::cmp::Reverse(number), e.path()))
            })
            .collect();
    found.sort();
    found.into_iter().map(|f| f.2).collect()
}

/// The size of a file, of a compressed one unpacked (as it says itself).
fn unpacked_size(path: &Path) -> u64 {
    let Ok(mut file) = File::open(path) else {
        return 0;
    };
    let len = file.metadata().map_or(0, |m| m.len());
    if !is_gz(path) {
        return len;
    }
    let mut size = [0u8; 4];
    if len < 18
        || file.seek(SeekFrom::End(-4)).is_err()
        || read_up_to(&mut file, &mut size) < size.len()
    {
        return 0;
    }
    u32::from_le_bytes(size) as u64
}

/// A file's bytes, unpacked, `max` at most.
fn read_whole(path: &Path, max: u64) -> std::io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    File::open(path)?.take(max).read_to_end(&mut bytes)?;
    if is_gz(path) {
        bytes =
            gunzip(&bytes, max as usize).ok_or_else(|| std::io::Error::other("not a gzip file"))?;
    }
    Ok(bytes)
}

/// Unpacks gzip data (all of its members), up to about `max` bytes. What is
/// damaged at the end is left out.
fn gunzip(mut data: &[u8], max: usize) -> Option<Vec<u8>> {
    use miniz_oxide::inflate::stream::{inflate, InflateState};
    use miniz_oxide::{DataFormat, MZFlush, MZStatus};
    let mut out = Vec::new();
    let mut buf = vec![0u8; 64 << 10];
    let mut any = false;
    while let Some(start) = gzip_header(data) {
        any = true;
        data = &data[start..];
        let mut state = InflateState::new_boxed(DataFormat::Raw);
        loop {
            let r = inflate(&mut state, data, &mut buf, MZFlush::None);
            data = &data[r.bytes_consumed..];
            out.extend_from_slice(&buf[..r.bytes_written]);
            match r.status {
                Ok(MZStatus::StreamEnd) => break,
                Ok(_) if r.bytes_consumed + r.bytes_written > 0 && out.len() < max => {}
                _ => return Some(out),
            }
        }
        // the checksum and the size
        data = data.get(8..).unwrap_or_default();
    }
    any.then_some(out)
}

/// The length of the gzip header `data` begins with.
fn gzip_header(data: &[u8]) -> Option<usize> {
    if data.len() < 18 || data[..3] != [0x1F, 0x8B, 8] {
        return None;
    }
    let flags = data[3];
    let mut at = 10;
    if flags & 4 != 0 {
        at += 2 + u16::from_le_bytes([data[at], data[at + 1]]) as usize;
    }
    // the file's name and a comment
    for bit in [8, 16] {
        if flags & bit != 0 {
            at += data.get(at..)?.iter().position(|c| *c == 0)? + 1;
        }
    }
    if flags & 2 != 0 {
        at += 2;
    }
    (at < data.len()).then_some(at)
}

// ----- in the background ------------------------------------------------------------

/// A log read and followed by a thread of its own, so that a slow disk or
/// network drive does not hold up the window. The thread ends when this is
/// dropped.
#[cfg(not(target_arch = "wasm32"))]
pub struct Follower {
    follow: std::sync::mpsc::Sender<bool>,
    pub events: std::sync::mpsc::Receiver<Event>,
}

#[cfg(not(target_arch = "wasm32"))]
impl Follower {
    /// How often the file is looked at, as often as Monitoring does.
    const EVERY: std::time::Duration = std::time::Duration::from_millis(500);

    /// Reads the log, then follows it while `follow`. `wake` is called when
    /// there are events.
    pub fn start(mut tail: Tail, follow: bool, wake: impl Fn() + Send + 'static) -> Follower {
        use std::sync::mpsc::{channel, RecvTimeoutError};
        let (control, asked) = channel();
        let (send, events) = channel();
        std::thread::spawn(move || {
            let mut follow = follow;
            let mut out = Vec::new();
            loop {
                let more = tail.poll(&mut out);
                if !out.is_empty() {
                    for e in out.drain(..) {
                        if send.send(e).is_err() {
                            return;
                        }
                    }
                    wake();
                }
                if more {
                    match asked.try_recv() {
                        Ok(f) => follow = f,
                        Err(std::sync::mpsc::TryRecvError::Disconnected) => return,
                        Err(std::sync::mpsc::TryRecvError::Empty) => {}
                    }
                    if follow {
                        continue;
                    }
                }
                if follow {
                    match asked.recv_timeout(Self::EVERY) {
                        Ok(f) => follow = f,
                        Err(RecvTimeoutError::Timeout) => {}
                        Err(RecvTimeoutError::Disconnected) => return,
                    }
                }
                while !follow {
                    match asked.recv() {
                        Ok(f) => follow = f,
                        Err(_) => return,
                    }
                }
            }
        });
        Follower {
            follow: control,
            events,
        }
    }

    pub fn set_follow(&self, on: bool) {
        // the thread only ends with this
        let _ = self.follow.send(on);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    struct Dir(PathBuf);

    impl Dir {
        fn new(name: &str) -> Dir {
            let d = std::env::temp_dir().join(format!("nex_log_{name}_{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&d);
            std::fs::create_dir_all(&d).unwrap();
            Dir(d)
        }

        fn write(&self, name: &str, text: &[u8]) -> PathBuf {
            let p = self.0.join(name);
            std::fs::write(&p, text).unwrap();
            p
        }

        fn add(&self, name: &str, text: &[u8]) {
            std::fs::OpenOptions::new()
                .append(true)
                .open(self.0.join(name))
                .unwrap()
                .write_all(text)
                .unwrap();
        }
    }

    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn start(path: &Path) -> Tail {
        Tail::new(path.to_path_buf(), Vec::new(), 0)
    }

    /// What a poll found, as text: a line each, "~" before one that
    /// replaces the last.
    fn poll(t: &mut Tail) -> Vec<String> {
        let mut out = Vec::new();
        while t.poll(&mut out) {}
        let mut said = Vec::new();
        for e in out {
            match e {
                Event::Lines {
                    batch,
                    replace_last,
                } => {
                    let mut at = 0;
                    for (i, l) in batch.lines.iter().enumerate() {
                        let mark = if replace_last && i == 0 { "~" } else { "" };
                        said.push(format!("{mark}{}", &batch.text[at..l.end]));
                        at = l.end;
                    }
                }
                Event::Rotated => said.push("(rotated)".into()),
                Event::Missing(_) => said.push("(missing)".into()),
                Event::Back => said.push("(back)".into()),
                Event::Loaded { .. } => {}
            }
        }
        said
    }

    #[test]
    fn follows_a_growing_file() {
        let d = Dir::new("grow");
        let p = d.write("a.log", b"one\r\ntwo\n");
        let mut t = start(&p);
        assert_eq!(poll(&mut t), ["one", "two"]);
        assert!(poll(&mut t).is_empty());
        d.add("a.log", b"three\nfo");
        assert_eq!(poll(&mut t), ["three"]);
        assert_eq!(poll(&mut t), ["fo"], "shown when nothing follows");
        assert!(poll(&mut t).is_empty());
        d.add("a.log", b"ur\nfive\n");
        assert_eq!(poll(&mut t), ["~four", "five"]);
    }

    #[test]
    fn a_renamed_log_is_read_to_its_end() {
        let d = Dir::new("rename");
        let p = d.write("a.log", b"one\ntwo\n");
        let mut t = start(&p);
        poll(&mut t);
        d.add("a.log", b"three\n");
        std::fs::rename(&p, d.0.join("a.log.1")).unwrap();
        assert_eq!(poll(&mut t), ["(missing)"]);
        assert!(poll(&mut t).is_empty());
        // longer than what was read of the old one
        d.write("a.log", b"four, a new file\nfive\n");
        assert_eq!(
            poll(&mut t),
            ["(back)", "three", "(rotated)", "four, a new file", "five"]
        );
        d.add("a.log", b"six\n");
        assert_eq!(poll(&mut t), ["six"]);
    }

    #[test]
    fn a_log_with_the_same_first_line_is_still_a_new_one() {
        let d = Dir::new("banner");
        let banner = "=".repeat(300);
        let p = d.write("a.log", format!("{banner}\none\ntwo\n").as_bytes());
        let mut t = start(&p);
        poll(&mut t);
        std::fs::rename(&p, d.0.join("a.1.log")).unwrap();
        d.write("a.log", format!("{banner}\nuno\ndos\ntres\n").as_bytes());
        assert_eq!(
            poll(&mut t),
            ["(rotated)", banner.as_str(), "uno", "dos", "tres"]
        );
    }

    #[test]
    fn copied_and_emptied() {
        let d = Dir::new("copy");
        let p = d.write("a.log", b"one\ntwo");
        let mut t = start(&p);
        assert_eq!(poll(&mut t), ["one", "two"]);
        d.add("a.log", b" and more\nthree\n");
        std::fs::copy(&p, d.0.join("a.log.1")).unwrap();
        d.write("a.log", b"");
        assert_eq!(poll(&mut t), ["~two and more", "three", "(rotated)"]);
        // a writer that goes on at its old place leaves zeros
        d.write("a.log", b"\0\0\0\0four\n");
        assert_eq!(poll(&mut t), ["four"]);
    }

    #[test]
    fn rotated_names() {
        for (name, other) in [
            ("app.log", "app.log.1"),
            ("app.log", "app.log.12.gz"),
            ("app.log", "app.log-20261222"),
            ("app.log", "app.log.2026-12-22_15"),
            ("app.log", "app.1.log"),
            ("app.log", "app-2026-12-22.log"),
            ("app.log", "app-2026-12-22-1.log.gz"),
            ("app.log", "app.log.old"),
            ("syslog", "syslog.1"),
            ("app-2026-12-22.log", "app-2026-12-21.log"),
            ("app-2026-12-22.log", "app-2026-12-21.log.gz"),
        ] {
            assert!(is_rotated_name(name, other), "{name} {other}");
        }
        for (name, other) in [
            ("app.log", "app.log"),
            ("app.log", "application.log"),
            ("app.log", "app-error.log"),
            ("app.log", "app.log.lock"),
            ("app.log", "app.log.1.zst"),
            ("app.log", "app.txt"),
            ("node1.log", "node2.log"),
        ] {
            assert!(!is_rotated_name(name, other), "{name} {other}");
        }
    }

    /// A gzip member that holds `text`.
    fn gzip(text: &[u8]) -> Vec<u8> {
        let mut z = vec![0x1F, 0x8B, 8, 8, 0, 0, 0, 0, 0, 3];
        z.extend_from_slice(b"name\0");
        z.extend(miniz_oxide::deflate::compress_to_vec(text, 6));
        z.extend([0; 4]);
        z.extend((text.len() as u32).to_le_bytes());
        z
    }

    #[test]
    fn older_files_come_first() {
        let d = Dir::new("older");
        let big = "x".repeat(200_000);
        let mut packed = gzip(b"zero\n");
        packed.extend(gzip(format!("{big}\n").as_bytes()));
        d.write("a.log.2.gz", &packed);
        std::thread::sleep(std::time::Duration::from_millis(20));
        d.write("a.log.1", b"two\nthree");
        std::thread::sleep(std::time::Duration::from_millis(20));
        let p = d.write("a.log", b"four\n");
        let old = rotated_files(&p);
        assert_eq!(old, [d.0.join("a.log.2.gz"), d.0.join("a.log.1")]);
        let mut t = Tail::new(p, old, 0);
        assert_eq!(poll(&mut t), ["zero", big.as_str(), "two", "three", "four"]);
        d.add("a.log", b"five\n");
        assert_eq!(poll(&mut t), ["five"]);
        // rotated and compressed at once
        d.add("a.log", b"six\n");
        d.write("a.log.1.gz", &gzip(b"four\nfive\nsix\n"));
        d.write("a.log", b"7\n");
        assert_eq!(poll(&mut t), ["six", "(rotated)", "7"]);
    }

    #[test]
    fn character_sets_and_colours() {
        let d = Dir::new("charset");
        let utf16 = |s: &str| -> Vec<u8> { s.encode_utf16().flat_map(u16::to_le_bytes).collect() };
        let p = d.write("w.log", &utf16("\u{feff}jedna č\r\ndva\r\n"));
        let mut t = start(&p);
        assert_eq!(poll(&mut t), ["jedna č", "dva"]);
        let more = utf16("tri\r\n");
        d.add("w.log", &more[..3]);
        assert!(poll(&mut t).is_empty());
        d.add("w.log", &more[3..]);
        assert_eq!(poll(&mut t), ["tri"]);
        let p = d.write("c.log", "\u{1b}[32mINFO\u{1b}[0m čau\n".as_bytes());
        assert_eq!(poll(&mut start(&p)), ["INFO čau"]);
        let p = d.write("l.log", b"caf\xE9\n");
        assert_eq!(poll(&mut start(&p)).len(), 1);
    }

    #[test]
    fn text_and_times_without_a_date() {
        let day = parse::days_from_civil(2026, 12, 22);
        let b = parse_text("23:59:00 a\n00:01:00 b\n c", day * 86_400 + 90, 0);
        let times: Vec<_> = b.lines.iter().map(|l| l.time).collect();
        let minute = 60 * parse::SECOND;
        assert_eq!(
            times,
            [
                Some(day * parse::DAY - minute),
                Some(day * parse::DAY + minute),
                None
            ]
        );
        assert!(parse_text("", 0, 0).lines.is_empty());
    }

    #[test]
    fn a_missing_file_is_waited_for() {
        let d = Dir::new("missing");
        let p = d.0.join("later.log");
        let mut t = start(&p);
        assert_eq!(poll(&mut t), ["(missing)"]);
        d.write("later.log", b"here\n");
        assert_eq!(poll(&mut t), ["(back)", "here"]);
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn a_follower_reads_in_the_background() {
        let d = Dir::new("follower");
        let p = d.write("a.log", b"one\n");
        let f = Follower::start(start(&p), true, || {});
        let wait = std::time::Duration::from_secs(20);
        assert!(matches!(
            f.events.recv_timeout(wait),
            Ok(Event::Lines { .. })
        ));
        assert!(matches!(
            f.events.recv_timeout(wait),
            Ok(Event::Loaded { skipped: 0 })
        ));
        d.add("a.log", b"two\n");
        assert!(matches!(
            f.events.recv_timeout(wait),
            Ok(Event::Lines { .. })
        ));
        f.set_follow(false);
    }

    /// Not run by default: how long a large log takes.
    /// `cargo test --release -p nex-log speed -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn speed() {
        let mut text = String::new();
        for i in 0..2_000_000 {
            text.push_str(&format!(
                "2026-12-22 15:{:02}:{:02},{:03} [worker-{}] INFO  com.example.Service - Request {i} took 12 ms\n",
                i / 60_000 % 60,
                i / 1000 % 60,
                i % 1000,
                i % 8
            ));
        }
        let t = std::time::Instant::now();
        let batch = parse_text(&text, 0, 0);
        println!("parse {} MB: {:?}", text.len() >> 20, t.elapsed());
        let mut m = crate::model::Merged::default();
        m.add_source();
        let t = std::time::Instant::now();
        m.append(0, &batch, false);
        println!("append: {:?}", t.elapsed());
        for (word, regex) in [("request 77", false), (r"Request \d+77 ", true)] {
            m.set_view(crate::model::View {
                filters: vec![crate::rules::Filter {
                    pattern: crate::rules::Pattern::new(word, regex, false),
                    exclude: false,
                    enabled: true,
                }],
                ..Default::default()
            });
            let t = std::time::Instant::now();
            while m.work(20_000) {}
            println!(
                "filter {word}: {:?}, {} lines",
                t.elapsed(),
                m.visible().len()
            );
        }
        let t = std::time::Instant::now();
        m.timeline(300);
        println!("timeline: {:?}", t.elapsed());
    }
}
