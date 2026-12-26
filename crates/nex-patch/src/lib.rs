//! Small updates: a patch turns the installed program into the package of a
//! newer version, so only what changed is downloaded.
//!
//! # What a patch makes
//!
//! A package holds the program compressed, and the smallest change makes all
//! that follows it in there another one. So a patch does not make the package
//! of the release but one with the same content that is not compressed
//! (`.github/scripts/small-updates.sh` makes that one first). It is
//! installed as the other one is.
//!
//! 1. The new program is made from the installed one: parts copied from it,
//!    with small differences, and bytes that are new. [`refs`] says how the
//!    addresses in the copied parts are dealt with.
//! 2. The package is put together from the new program and the bytes around
//!    it.
//!
//! # Trust
//!
//! Nothing here decides whether a patch is genuine. The updater
//! (`crates/notepadex/src/update/small.rs`) takes the SHA-256 of the patch and
//! of the package it makes from a file with NotepadEX's signature, and
//! checks both. A patch that is damaged is an error here, not a panic.
//!
//! # The file
//!
//! [`MAGIC`], and then [`PARTS`] parts, each with its length (8 bytes) and
//! packed with xz. The first is the [`Head`] as JSON; the others are bytes and
//! numbers of seven bits a byte, each kind by itself: they compress better.

#[cfg(feature = "make")]
pub mod make;
pub mod refs;

use refs::{Copied, Guess, Moves, Section};
use serde::{Deserialize, Serialize};
use sha2::Digest as _;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

/// The number at the end is the version of the format. It has to change with
/// everything that changes what [`refs`] guesses.
pub const MAGIC: &[u8; 8] = b"NEXPATC1";

/// No copy is longer: one at a time is in memory.
pub const LONGEST: u64 = 1 << 20;

/// The parts of the file, after the head.
#[derive(Default)]
struct Parts {
    /// New bytes before each copy, and after the last one.
    fresh: Vec<u8>,
    /// How many bytes are copied.
    lengths: Vec<u8>,
    /// From where, seen from the end of the copy before.
    places: Vec<u8>,
    /// How many of the copied bytes are as guessed, before each that is not.
    gaps: Vec<u8>,
    /// What to add to those.
    wrong: Vec<u8>,
    /// The new bytes.
    bytes: Vec<u8>,
    /// The same for the packages: the bytes before each piece, its length,
    /// its file and its place.
    pieces: Vec<u8>,
    around: Vec<u8>,
}

const PARTS: usize = 9;

impl Parts {
    fn all(&mut self) -> [&mut Vec<u8>; PARTS - 1] {
        [
            &mut self.fresh,
            &mut self.lengths,
            &mut self.places,
            &mut self.gaps,
            &mut self.wrong,
            &mut self.bytes,
            &mut self.pieces,
            &mut self.around,
        ]
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Head {
    pub files: Vec<Changed>,
    pub packages: Vec<Package>,
}

/// A file of the installed version, and what it becomes.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Changed {
    pub name: String,
    pub old: Sum,
    pub new: Sum,
    /// Where the program is in memory, in the old and in the new version.
    base: (u64, u64),
    sections: Vec<Section>,
    copies: u64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Package {
    pub name: String,
    pub sum: Sum,
    pieces: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Sum {
    pub size: u64,
    /// In hexadecimal.
    pub sha256: String,
}

impl Sum {
    pub fn of(mut from: impl Read) -> std::io::Result<Sum> {
        let mut to = Summing::new(std::io::sink());
        std::io::copy(&mut from, &mut to)?;
        Ok(to.sum())
    }

    pub fn of_file(path: &Path) -> std::io::Result<Sum> {
        Self::of(std::fs::File::open(path)?)
    }
}

/// Adds up what is written to `to`.
struct Summing<W> {
    to: W,
    size: u64,
    hash: sha2::Sha256,
}

impl<W: Write> Summing<W> {
    fn new(to: W) -> Self {
        Summing {
            to,
            size: 0,
            hash: sha2::Sha256::new(),
        }
    }

    fn sum(self) -> Sum {
        let hash = self.hash.finalize();
        Sum {
            size: self.size,
            sha256: hash.iter().map(|b| format!("{b:02x}")).collect(),
        }
    }
}

impl<W: Write> Write for Summing<W> {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        let n = self.to.write(bytes)?;
        self.hash.update(&bytes[..n]);
        self.size += n as u64;
        Ok(n)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.to.flush()
    }
}

/// The patches of a release for one system. The release has this as JSON, and
/// NotepadEX's signature for it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct List {
    pub patches: Vec<Entry>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Entry {
    /// The file of the patch, in the same release.
    pub file: String,
    pub sum: Sum,
    /// The files of the installed version that it is for.
    pub installed: Vec<Named>,
    /// The packages it can make.
    pub packages: Vec<Named>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Named {
    pub name: String,
    pub sum: Sum,
}

const DAMAGED: &str = "the small update is damaged";

fn damaged<T>(_: T) -> String {
    DAMAGED.into()
}

/// Reads one of the [`Parts`].
struct Bytes<'a>(&'a [u8]);

impl<'a> Bytes<'a> {
    fn take(&mut self, n: u64) -> Result<&'a [u8], String> {
        let n = usize::try_from(n).map_err(damaged)?;
        let (now, rest) = self.0.split_at_checked(n).ok_or(DAMAGED)?;
        self.0 = rest;
        Ok(now)
    }

    fn number(&mut self) -> Result<u64, String> {
        let mut n = 0;
        for shift in (0..64).step_by(7) {
            let b = self.take(1)?[0];
            n |= u64::from(b & 0x7f) << shift;
            if b & 0x80 == 0 {
                return Ok(n);
            }
        }
        Err(DAMAGED.into())
    }

    /// The place `n` away from `from`, forwards or backwards.
    fn place(&mut self, from: u64) -> Result<u64, String> {
        let n = self.number()?;
        let away = (n >> 1) as i64 ^ -((n & 1) as i64);
        from.checked_add_signed(away).ok_or(DAMAGED.into())
    }
}

/// Reads `len` bytes at `at`.
fn read_at(file: &mut std::fs::File, at: u64, len: u64) -> std::io::Result<Vec<u8>> {
    let mut b = vec![0; len as usize];
    file.seek(SeekFrom::Start(at))?;
    file.read_exact(&mut b)?;
    Ok(b)
}

/// A file that is deleted when it is not needed any more.
struct Temporary(PathBuf);

impl Drop for Temporary {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

pub struct Patch {
    pub head: Head,
    parts: Parts,
}

impl Patch {
    pub fn read(mut from: impl Read) -> Result<Patch, String> {
        let mut all = Vec::new();
        from.read_to_end(&mut all).map_err(|e| e.to_string())?;
        let mut all = Bytes(&all);
        if all.take(8)? != MAGIC {
            return Err("the small update is of another kind".into());
        }
        let mut unpack = || {
            let len = u64::from_le_bytes(all.take(8)?.try_into().map_err(damaged)?);
            let mut part = Vec::new();
            lzma_rs::xz_decompress(&mut all.take(len)?, &mut part).map_err(damaged)?;
            Ok::<_, String>(part)
        };
        let head = serde_json::from_slice(&unpack()?).map_err(damaged)?;
        let mut parts = Parts::default();
        for p in parts.all() {
            *p = unpack()?;
        }
        Ok(Patch { head, parts })
    }

    /// Makes the package called `name` at `to`. `installed` says where a file
    /// of the installed version is. What is needed in between is put beside
    /// `to`. `go_on` is asked from time to time.
    pub fn apply(
        &self,
        name: &str,
        installed: impl Fn(&str) -> PathBuf,
        to: &Path,
        go_on: impl Fn() -> bool,
    ) -> Result<Sum, String> {
        let n = self.head.packages.iter().position(|p| p.name == name);
        let n = n.ok_or("the small update is for another package")?;
        for f in &self.head.files {
            let path = installed(&f.name);
            // the size first: it says the same at once
            let size = path.metadata().map_err(|e| e.to_string())?.len();
            if size != f.old.size || Sum::of_file(&path).map_err(|e| e.to_string())? != f.old {
                return Err(format!("{} is not the one of the release", f.name));
            }
        }
        let mut made = Vec::new();
        let mut from = Parts::readers(&self.parts);
        for (i, f) in self.head.files.iter().enumerate() {
            let mut path = to.as_os_str().to_os_string();
            path.push(format!(".{i}"));
            let new = Temporary(path.into());
            let mut old = std::fs::File::open(installed(&f.name)).map_err(|e| e.to_string())?;
            let out = std::fs::File::create(&new.0).map_err(|e| e.to_string())?;
            let mut out = Summing::new(std::io::BufWriter::with_capacity(1 << 20, out));
            f.make(&mut from, &mut old, &mut out, &go_on)?;
            out.flush().map_err(|e| e.to_string())?;
            if out.sum() != f.new {
                return Err(format!("{} was not made as it should be", f.name));
            }
            made.push(new);
        }
        let done = self.put_together(n, &made, to, &go_on);
        if done.is_err() {
            let _ = std::fs::remove_file(to);
        }
        done
    }

    fn put_together(
        &self,
        n: usize,
        made: &[Temporary],
        to: &Path,
        go_on: &impl Fn() -> bool,
    ) -> Result<Sum, String> {
        let text = |e: std::io::Error| e.to_string();
        let opened: Result<Vec<_>, _> = made.iter().map(|m| std::fs::File::open(&m.0)).collect();
        let mut files = opened.map_err(text)?;
        let mut pieces = Bytes(&self.parts.pieces);
        let mut around = Bytes(&self.parts.around);
        let out = std::fs::File::create(to).map_err(text)?;
        let mut out = Summing::new(std::io::BufWriter::with_capacity(1 << 20, out));
        for (i, p) in self.head.packages.iter().enumerate().take(n + 1) {
            let mut place = 0;
            for _ in 0..p.pieces {
                if !go_on() {
                    return Err("cancelled".into());
                }
                let before = around.take(pieces.number()?)?;
                let len = pieces.number()?;
                let file = pieces.number()?;
                let at = pieces.place(place)?;
                if len > LONGEST {
                    return Err(DAMAGED.into());
                }
                place = at + len;
                if i == n {
                    let file = files.get_mut(file as usize).ok_or(DAMAGED)?;
                    out.write_all(before).map_err(text)?;
                    out.write_all(&read_at(file, at, len).map_err(text)?)
                        .map_err(text)?;
                }
            }
            let after = around.take(pieces.number()?)?;
            if i == n {
                out.write_all(after).map_err(text)?;
            }
        }
        out.flush().map_err(text)?;
        out.to.get_ref().sync_all().map_err(text)?;
        let sum = out.sum();
        if sum != self.head.packages[n].sum {
            return Err("the package was not made as it should be".into());
        }
        Ok(sum)
    }
}

/// What is left of each of the [`Parts`] for the files.
struct Readers<'a> {
    fresh: Bytes<'a>,
    lengths: Bytes<'a>,
    places: Bytes<'a>,
    gaps: Bytes<'a>,
    wrong: Bytes<'a>,
    bytes: Bytes<'a>,
}

impl Parts {
    fn readers(&self) -> Readers<'_> {
        Readers {
            fresh: Bytes(&self.fresh),
            lengths: Bytes(&self.lengths),
            places: Bytes(&self.places),
            gaps: Bytes(&self.gaps),
            wrong: Bytes(&self.wrong),
            bytes: Bytes(&self.bytes),
        }
    }
}

impl Changed {
    /// Writes the new file.
    fn make(
        &self,
        from: &mut Readers,
        old: &mut std::fs::File,
        out: &mut impl Write,
        go_on: &impl Fn() -> bool,
    ) -> Result<(), String> {
        let text = |e: std::io::Error| e.to_string();
        // All the copies first: they say where everything went.
        let (mut at, mut place) = (0u64, 0u64);
        let mut copies = Vec::new();
        for _ in 0..self.copies {
            at = at.checked_add(from.fresh.number()?).ok_or(DAMAGED)?;
            let len = from.lengths.number()?;
            let old = from.places.place(place)?;
            if len > LONGEST || old + len > self.old.size {
                return Err(DAMAGED.into());
            }
            copies.push(Copied { old, new: at, len });
            place = old + len;
            at += len;
        }
        let last = from.fresh.number()?;
        let mut guess = Guess::new(Moves::new(self.base, self.sections.clone(), &copies));
        // the bytes that are right before the next one that is not
        let mut right = from.gaps.number()?;
        let mut at = 0;
        for c in copies {
            if !go_on() {
                return Err("cancelled".into());
            }
            out.write_all(from.bytes.take(c.new - at)?).map_err(text)?;
            at = c.new + c.len;
            let was = read_at(old, c.old, c.len).map_err(text)?;
            let mut failed = None;
            let is = guess.copy(&was, c, |part| {
                let mut rest = part;
                while right < rest.len() as u64 {
                    let i = right as usize;
                    match (from.wrong.take(1), from.gaps.number()) {
                        (Ok(add), Ok(next)) => {
                            rest[i] = rest[i].wrapping_add(add[0]);
                            right = next;
                        }
                        (Err(e), _) | (_, Err(e)) => {
                            failed = Some(e);
                            right = u64::MAX;
                        }
                    }
                    rest = &mut rest[i + 1..];
                }
                right -= rest.len() as u64;
            });
            if let Some(e) = failed {
                return Err(e);
            }
            out.write_all(&is).map_err(text)?;
        }
        out.write_all(from.bytes.take(last)?).map_err(text)
    }
}
