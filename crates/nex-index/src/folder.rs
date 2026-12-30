//! The index of one folder, in memory and on disk.

use crate::{Need, Signature};
use std::collections::HashMap;
use std::fs::Metadata;
use std::io;
use std::path::Path;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// What tells that a file is the one that was indexed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Stamp {
    pub len: u64,
    /// When it was written, in nanoseconds since 1970.
    pub modified: i64,
    /// When anything about it was changed, which no program can set back
    /// (0 where the system does not tell).
    pub changed: i64,
}

/// File systems tell times to two seconds (FAT) or better.
const TICK: Duration = Duration::from_secs(2);

fn nanos(t: SystemTime) -> i64 {
    match t.duration_since(UNIX_EPOCH) {
        Ok(d) => i64::try_from(d.as_nanos()).unwrap_or(i64::MAX),
        Err(e) => i64::try_from(e.duration().as_nanos()).map_or(i64::MIN, |n| -n),
    }
}

impl Stamp {
    pub fn of(meta: &Metadata) -> Option<Stamp> {
        #[cfg(unix)]
        let changed = {
            use std::os::unix::fs::MetadataExt;
            meta.ctime()
                .saturating_mul(1_000_000_000)
                .saturating_add(meta.ctime_nsec())
        };
        #[cfg(not(unix))]
        let changed = 0;
        Some(Stamp {
            len: meta.len(),
            modified: nanos(meta.modified().ok()?),
            changed,
        })
    }

    /// Whether the file was left alone long enough before `now` for any
    /// change after it to give another stamp.
    pub fn settled(&self, now: SystemTime) -> bool {
        let before = nanos(now.checked_sub(TICK).unwrap_or(UNIX_EPOCH));
        self.modified < before && self.changed < before
    }
}

/// What is known of a file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub stamp: Stamp,
    /// None: it has no text to search (a picture, a program).
    pub signature: Option<Signature>,
}

impl Entry {
    /// What a search for `need` does with the file while it is as it was.
    pub fn verdict(&self, need: &Need) -> Verdict {
        match &self.signature {
            Some(s) if need.met_by(s) => Verdict::Read,
            _ => Verdict::Skip,
        }
    }
}

/// What a search does with a file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    /// No match is in it.
    Skip,
    /// It may hold a match.
    Read,
    /// It is not in the index, or was changed since.
    Unknown,
}

/// The files of a folder, by their path from it.
#[derive(Debug, Default, PartialEq)]
pub struct Folder {
    files: HashMap<Box<str>, Entry>,
    /// The bytes of the signatures.
    size: usize,
}

const MAGIC: &[u8; 8] = b"NEXIDX\x01\n";

impl Folder {
    pub fn len(&self) -> usize {
        self.files.len()
    }

    pub fn is_empty(&self) -> bool {
        self.files.is_empty()
    }

    /// The bytes its signatures take.
    pub fn size(&self) -> usize {
        self.size
    }

    pub fn get(&self, file: &str) -> Option<&Entry> {
        self.files.get(file)
    }

    /// All files, in any order.
    pub fn iter(&self) -> impl Iterator<Item = (&str, &Entry)> {
        self.files.iter().map(|(file, entry)| (&**file, entry))
    }

    pub fn insert(&mut self, file: &str, entry: Entry) {
        self.remove(file);
        self.size += size(&entry);
        self.files.insert(file.into(), entry);
    }

    pub fn remove(&mut self, file: &str) -> bool {
        let old = self.files.remove(file);
        self.size -= old.as_ref().map_or(0, size);
        old.is_some()
    }

    /// Forgets the files `keep` is false for; how many.
    pub fn retain(&mut self, mut keep: impl FnMut(&str) -> bool) -> usize {
        let before = self.files.len();
        let mut gone = 0;
        self.files.retain(|file, entry| {
            let keep = keep(file);
            if !keep {
                gone += size(entry);
            }
            keep
        });
        self.size -= gone;
        before - self.files.len()
    }

    /// What a search for `need` does with `file`, which has `stamp` now.
    pub fn check(&self, file: &str, stamp: Stamp, need: &Need) -> Verdict {
        match self.files.get(file) {
            Some(e) if e.stamp == stamp => e.verdict(need),
            _ => Verdict::Unknown,
        }
    }

    /// The index as a file. `about` says what it was made of and how: an
    /// index is only read back for the same.
    pub fn to_bytes(&self, about: &str) -> Vec<u8> {
        let mut out = Vec::with_capacity(self.size + self.files.len() * 96 + 64);
        out.extend_from_slice(MAGIC);
        put(&mut out, about.as_bytes());
        for (file, e) in &self.files {
            put(&mut out, file.as_bytes());
            out.extend_from_slice(&e.stamp.len.to_le_bytes());
            out.extend_from_slice(&e.stamp.modified.to_le_bytes());
            out.extend_from_slice(&e.stamp.changed.to_le_bytes());
            out.push(u8::from(e.signature.is_some()));
            put(&mut out, e.signature.as_ref().map_or(&[], |s| s.bytes()));
        }
        let sum = crc32fast::hash(&out);
        out.extend_from_slice(&sum.to_le_bytes());
        out
    }

    /// None for a file that is damaged, of another version or not about
    /// `about`.
    pub fn from_bytes(bytes: &[u8], about: &str) -> Option<Folder> {
        let (body, sum) = bytes.split_last_chunk::<4>()?;
        let mut rest = body.strip_prefix(MAGIC)?;
        if crc32fast::hash(body) != u32::from_le_bytes(*sum) || take(&mut rest)? != about.as_bytes()
        {
            return None;
        }
        let mut out = Folder::default();
        while !rest.is_empty() {
            let file = std::str::from_utf8(take(&mut rest)?).ok()?;
            let stamp = Stamp {
                len: u64::from_le_bytes(eight(&mut rest)?),
                modified: i64::from_le_bytes(eight(&mut rest)?),
                changed: i64::from_le_bytes(eight(&mut rest)?),
            };
            let (text, after) = rest.split_first()?;
            rest = after;
            let signature = take(&mut rest)?;
            let signature = (*text != 0).then(|| Signature::from_bytes(signature));
            out.insert(file, Entry { stamp, signature });
        }
        Some(out)
    }

    pub fn load(path: &Path, about: &str) -> io::Result<Option<Folder>> {
        Ok(Folder::from_bytes(&std::fs::read(path)?, about))
    }
}

fn size(e: &Entry) -> usize {
    e.signature.as_ref().map_or(0, |s| s.bytes().len())
}

/// `bytes`, their length first.
fn put(out: &mut Vec<u8>, bytes: &[u8]) {
    out.extend_from_slice(&(bytes.len() as u32).to_le_bytes());
    out.extend_from_slice(bytes);
}

fn take<'a>(from: &mut &'a [u8]) -> Option<&'a [u8]> {
    let (len, rest) = from.split_first_chunk::<4>()?;
    let (bytes, rest) = rest.split_at_checked(u32::from_le_bytes(*len) as usize)?;
    *from = rest;
    Some(bytes)
}

fn eight(from: &mut &[u8]) -> Option<[u8; 8]> {
    let (bytes, rest) = from.split_first_chunk::<8>()?;
    *from = rest;
    Some(*bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Maker;

    const STAMP: Stamp = Stamp {
        len: 12,
        modified: 5,
        changed: 6,
    };

    fn folder() -> Folder {
        let mut f = Folder::default();
        let signature = Some(Maker::default().make("fn main() {}"));
        f.insert(
            "src/main.rs",
            Entry {
                stamp: STAMP,
                signature,
            },
        );
        f.insert(
            "logo.png",
            Entry {
                stamp: STAMP,
                signature: None,
            },
        );
        f
    }

    #[test]
    fn verdicts() {
        let f = folder();
        let (main, other, nothing) = (
            Need::of_pattern("main"),
            Need::of_pattern("other"),
            Need::of_pattern("^"),
        );
        assert_eq!(f.check("src/main.rs", STAMP, &main), Verdict::Read);
        assert_eq!(f.check("src/main.rs", STAMP, &nothing), Verdict::Read);
        assert_eq!(f.check("src/main.rs", STAMP, &other), Verdict::Skip);
        assert_eq!(f.check("logo.png", STAMP, &nothing), Verdict::Skip);
        assert_eq!(f.check("new.rs", STAMP, &other), Verdict::Unknown);
        for changed in [
            Stamp { len: 13, ..STAMP },
            Stamp {
                modified: 6,
                ..STAMP
            },
            Stamp {
                changed: 7,
                ..STAMP
            },
        ] {
            assert_eq!(f.check("src/main.rs", changed, &other), Verdict::Unknown);
        }
    }

    #[test]
    fn size_is_kept() {
        let mut f = folder();
        let full = f.size();
        assert!(full > 0);
        let main = f.get("src/main.rs").unwrap().clone();
        f.insert("src/main.rs", main);
        assert_eq!(f.size(), full);
        assert_eq!(f.retain(|p| p != "src/main.rs"), 1);
        assert_eq!((f.size(), f.len()), (0, 1));
    }

    #[test]
    fn comes_back_from_disk() {
        let f = folder();
        let bytes = f.to_bytes("/w utf-8");
        assert_eq!(Folder::from_bytes(&bytes, "/w utf-8").as_ref(), Some(&f));
        assert_eq!(Folder::from_bytes(&bytes, "/w 1252"), None);
        // cut short or changed anywhere, it is not believed
        for n in 0..bytes.len() {
            assert_eq!(Folder::from_bytes(&bytes[..n], "/w utf-8"), None);
            let mut bad = bytes.clone();
            bad[n] ^= 0x10;
            assert_eq!(Folder::from_bytes(&bad, "/w utf-8"), None);
        }
    }

    #[test]
    fn a_file_just_written_is_not_settled() {
        let now = SystemTime::now();
        let at = |ago: u64| nanos(now - Duration::from_secs(ago));
        let stamp = |modified, changed| Stamp {
            len: 0,
            modified,
            changed,
        };
        assert!(stamp(at(5), at(5)).settled(now));
        assert!(!stamp(at(1), at(5)).settled(now));
        // its time was set back
        assert!(!stamp(at(500), at(0)).settled(now));
    }
}
