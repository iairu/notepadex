//! Makes a patch: finds what a new version has from the old one.

use crate::refs::{arm, references, Copied, Guess, Kind, Moves, Place, Section};
use crate::{Changed, Head, Package, Parts, Sum, LONGEST, MAGIC};
use object::{Object as _, ObjectSection as _, SectionKind};
use std::collections::HashMap;
use std::io::Write as _;

/// A file of the program, before and after.
pub struct File {
    pub name: String,
    pub old: Vec<u8>,
    pub new: Vec<u8>,
}

/// Makes the patch that turns the old files into the new ones, and those into
/// `packages` (name and content). `pack` is [`xz`].
pub fn patch(
    files: &[File],
    packages: &[(String, Vec<u8>)],
    pack: impl Fn(&[u8]) -> Result<Vec<u8>, String> + Sync,
) -> Result<Vec<u8>, String> {
    let mut parts = Parts::default();
    let head = Head {
        files: files.iter().map(|f| changed(f, &mut parts)).collect(),
        packages: packages
            .iter()
            .map(|(name, content)| Package {
                name: name.clone(),
                sum: sum(content),
                pieces: pieces(content, files, &mut parts),
            })
            .collect(),
    };
    let head = serde_json::to_vec(&head).map_err(|e| e.to_string())?;
    let all: Vec<&[u8]> = std::iter::once(&head[..])
        .chain(parts.all().map(|p| &p[..]))
        .collect();
    let packed: Vec<_> = std::thread::scope(|s| {
        let threads: Vec<_> = all.into_iter().map(|p| s.spawn(|| pack(p))).collect();
        threads.into_iter().map(|t| t.join().unwrap()).collect()
    });
    let mut out = MAGIC.to_vec();
    for p in packed {
        let p = p?;
        out.extend_from_slice(&(p.len() as u64).to_le_bytes());
        out.extend_from_slice(&p);
    }
    Ok(out)
}

pub fn sum(bytes: &[u8]) -> Sum {
    Sum::of(bytes).expect("reading memory")
}

/// Packs with the xz program: lzma-rs only unpacks well.
pub fn xz(bytes: &[u8]) -> Result<Vec<u8>, String> {
    use std::process::{Command, Stdio};
    let mut xz = Command::new("xz")
        .args(["-9e", "-T1", "--check=crc32", "-c"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .map_err(|e| format!("xz: {e}"))?;
    let mut to = xz.stdin.take().ok_or("xz takes nothing")?;
    let out = std::thread::scope(|s| {
        s.spawn(move || to.write_all(bytes));
        xz.wait_with_output()
    });
    let out = out.map_err(|e| format!("xz: {e}"))?;
    if out.status.success() {
        Ok(out.stdout)
    } else {
        Err(format!("xz: {}", out.status))
    }
}

// ----- numbers ----------------------------------------------------------------

fn put(out: &mut Vec<u8>, mut n: u64) {
    while n >= 0x80 {
        out.push(n as u8 | 0x80);
        n >>= 7;
    }
    out.push(n as u8);
}

fn put_place(out: &mut Vec<u8>, n: u64, from: u64) {
    let away = n.wrapping_sub(from) as i64;
    put(out, (away << 1 ^ away >> 63) as u64);
}

// ----- the parts of a program -------------------------------------------------

/// Where a program is in memory, and its parts by name.
type Layout = (u64, Vec<(String, Kind, Place)>);

fn layout(file: &[u8]) -> Layout {
    // the program for Apple silicon and the one for Intel, in one file
    if let Ok(both) = object::read::macho::MachOFatFile32::parse(file) {
        let mut all = Vec::new();
        for (n, one) in both.arches().iter().enumerate() {
            use object::read::macho::FatArch as _;
            let (from, _) = one.file_range();
            let Ok(data) = one.data(file) else { continue };
            // The two are at the same place in memory. What is above it
            // says which of them is meant.
            all.extend(layout_of(data).1.into_iter().map(|(name, kind, p)| {
                let offset = p.offset + from;
                (format!("{n} {name}"), kind, Place { offset, ..p })
            }));
        }
        return (0, all);
    }
    layout_of(file)
}

fn layout_of(file: &[u8]) -> Layout {
    let Ok(program) = object::File::parse(file) else {
        return (0, Vec::new());
    };
    let arm = program.architecture() == object::Architecture::Aarch64;
    let intel = program.architecture() == object::Architecture::X86_64;
    let parts = program.sections().filter_map(|s| {
        let name = s.name().ok()?.to_string();
        let (offset, len) = s.file_range().unwrap_or_default();
        let kind = match s.kind() {
            SectionKind::Text if arm => Kind::Arm,
            SectionKind::Text if intel => Kind::Code,
            _ if name == ".pdata" => Kind::Rva,
            _ => Kind::Data,
        };
        let place = Place {
            offset,
            len: len.min(s.size()),
            address: s.address(),
            memory: s.size(),
        };
        // (what is not in memory has no address)
        (place.address != 0).then_some((name, kind, place))
    });
    (program.relative_address_base(), parts.collect())
}

fn sections(old: &Layout, new: &Layout) -> Vec<Section> {
    let mut both: Vec<Section> = old
        .1
        .iter()
        .filter_map(|(name, kind, old)| {
            let (.., new) = new.1.iter().find(|n| n.0 == *name && n.1 == *kind)?;
            Some(Section {
                kind: *kind,
                old: *old,
                new: *new,
            })
        })
        .collect();
    both.sort_by_key(|s| s.old.offset);
    both
}

// ----- the files --------------------------------------------------------------

fn changed(file: &File, parts: &mut Parts) -> Changed {
    let (old, new) = (&file.old[..], &file.new[..]);
    let (was, is) = (layout(old), layout(new));
    let base = (was.0, is.0);
    let sections = sections(&was, &is);
    let mut copies = compare(old, new, &sections);
    let moves = Moves::new(base, sections.clone(), &copies);
    entries(old, new, Guess::new(moves), &sections, &mut copies);

    let mut guess = Guess::new(Moves::new(base, sections.clone(), &copies));
    let (mut at, mut place, mut right) = (0, 0, 0u64);
    for &c in &copies {
        put(&mut parts.fresh, c.new - at);
        put(&mut parts.lengths, c.len);
        put_place(&mut parts.places, c.old, place);
        parts.bytes.extend(&new[at as usize..c.new as usize]);
        at = c.new + c.len;
        place = c.old + c.len;
        let mut truth = &new[c.new as usize..at as usize];
        guess.copy(&old[c.old as usize..place as usize], c, |part| {
            let (now, rest) = truth.split_at(part.len());
            truth = rest;
            for (is, should) in part.iter_mut().zip(now) {
                if is == should {
                    right += 1;
                } else {
                    put(&mut parts.gaps, right);
                    parts.wrong.push(should.wrapping_sub(*is));
                    *is = *should;
                    right = 0;
                }
            }
        });
    }
    put(&mut parts.fresh, new.len() as u64 - at);
    put(&mut parts.gaps, right);
    parts.bytes.extend(&new[at as usize..]);
    Changed {
        name: file.name.clone(),
        old: sum(old),
        new: sum(new),
        base,
        sections,
        copies: copies.len() as u64,
    }
}

/// Without the addresses, which are different everywhere.
fn plain(file: &[u8], sections: &[Section], place: impl Fn(&Section) -> Place) -> Vec<u8> {
    let mut plain = file.to_vec();
    for s in sections {
        let p = place(s);
        let range = p.offset as usize..(p.offset + p.len) as usize;
        let (was, is) = (&file[range.clone()], &mut plain[range]);
        match s.kind {
            Kind::Code => references(was, |at| {
                let far = i32::from_le_bytes(was[at..at + 4].try_into().unwrap());
                // in the program: the constants are beside the code
                let to = at as i64 + i64::from(far);
                let len = was.len() as i64;
                let good = -len < to && to < len * 2;
                if good {
                    is[at..at + 4].fill(0);
                }
                good
            }),
            Kind::Arm => {
                for i in is.as_chunks_mut::<4>().0 {
                    let n = u32::from_le_bytes(*i);
                    if arm::branch(n).is_some() {
                        *i = arm::with_branch(n, 0).to_le_bytes();
                    } else if arm::page(n, 0).is_some() {
                        *i = arm::with_page(n, 0, 0).to_le_bytes();
                    }
                }
            }
            Kind::Data | Kind::Rva => {}
        }
    }
    plain
}

/// The bytes that are compared to find a place, and how far apart the places
/// are that can be found.
const WINDOW: usize = 16;
const STEP: usize = 4;
const BITS: u32 = 24;

/// The places in a file by a number made from the bytes there.
struct Index<'a> {
    file: &'a [u8],
    starts: Vec<u32>,
    places: Vec<u32>,
}

fn number(b: &[u8]) -> usize {
    let a = u64::from_le_bytes(b[..8].try_into().unwrap());
    let c = u64::from_le_bytes(b[8..16].try_into().unwrap());
    let mixed = a ^ c.rotate_left(29).wrapping_mul(0x9e37_79b9_7f4a_7c15);
    (mixed.wrapping_mul(0xd6e8_feb8_6659_fd93) >> (64 - BITS)) as usize
}

/// The same byte again and again is everywhere.
fn dull(b: &[u8]) -> bool {
    b[1..WINDOW] == b[..WINDOW - 1]
}

impl<'a> Index<'a> {
    fn new(file: &'a [u8]) -> Index<'a> {
        let places = || {
            (0..file.len().saturating_sub(WINDOW - 1))
                .step_by(STEP)
                .filter(|&i| !dull(&file[i..]))
        };
        let mut starts = vec![0u32; (1 << BITS) + 1];
        for i in places() {
            starts[number(&file[i..]) + 1] += 1;
        }
        for i in 1..starts.len() {
            starts[i] += starts[i - 1];
        }
        let mut next = starts.clone();
        let mut sorted = vec![0; starts[starts.len() - 1] as usize];
        for i in places() {
            let n = &mut next[number(&file[i..])];
            sorted[*n as usize] = i as u32;
            *n += 1;
        }
        Index {
            file,
            starts,
            places: sorted,
        }
    }

    /// Where `window` is in the file: some places, those nearest to `near`.
    fn find(&self, window: &[u8], near: usize) -> impl Iterator<Item = usize> + '_ {
        const LOOK: usize = 24;
        let window: [u8; WINDOW] = window[..WINDOW].try_into().unwrap();
        let n = number(&window);
        let all = &self.places[self.starts[n] as usize..self.starts[n + 1] as usize];
        let middle = all.partition_point(|&p| (p as usize) < near);
        let some = &all[middle.saturating_sub(LOOK)..(middle + LOOK).min(all.len())];
        some.iter()
            .map(|&p| p as usize)
            .filter(move |&p| self.file[p..p + WINDOW] == window)
    }
}

/// How many bytes are about the same, and how good that is.
fn along<'a>(pairs: impl Iterator<Item = (&'a u8, &'a u8)>) -> (usize, i64) {
    let (mut score, mut best, mut len) = (0i64, 0, 0);
    for (i, (a, b)) in pairs.enumerate() {
        if a == b {
            score += 1;
            if score > best {
                (best, len) = (score, i + 1);
            }
        } else {
            score -= 3;
            if score < best - 30 {
                break;
            }
        }
    }
    (len, best)
}

/// What `new` has from `old`, in the order of `new`. Without the
/// [`Kind::Rva`] sections.
fn compare(old: &[u8], new: &[u8], sections: &[Section]) -> Vec<Copied> {
    /// A copy costs a few bytes too.
    const WORTH: i64 = 24;
    let old = &plain(old, sections, |s| s.old)[..];
    let new = &plain(new, sections, |s| s.new)[..];
    let index = Index::new(old);
    // no copy goes over the border of a section
    let mut borders: Vec<usize> = sections
        .iter()
        .flat_map(|s| [s.new.offset, s.new.offset + s.new.len])
        .map(|b| b as usize)
        .chain([new.len()])
        .collect();
    borders.sort_unstable();
    let mut found = Vec::new();
    // where the bytes after the last copy were in `old`, if they are the next
    let (mut done, mut expected) = (0, 0);
    let mut at = 0;
    while at < new.len() {
        let entries = |s: &&Section| s.kind == Kind::Rva && s.new.has(at as u64);
        if let Some(s) = sections.iter().find(entries) {
            at = (s.new.offset + s.new.len) as usize;
            (done, expected) = (at, (s.old.offset + s.old.len) as usize);
            continue;
        }
        let start = borders.partition_point(|&b| b <= at);
        let (from, new) = (
            done.max(start.checked_sub(1).map_or(0, |b| borders[b])),
            &new[..borders[start]],
        );
        let near = expected + (at - done);
        let (mut score, mut place, mut len) = (0, 0, 0);
        let mut consider = |o: usize| {
            if o < old.len() {
                let (l, s) = along(new[at..].iter().zip(&old[o..]));
                if s > score {
                    (score, place, len) = (s, o, l);
                }
            }
        };
        consider(near);
        if at + WINDOW <= new.len() && !dull(&new[at..]) {
            index.find(&new[at..], near).for_each(consider);
        }
        if score < WORTH {
            at += 1;
            continue;
        }
        let before = new[from..at].iter().rev().zip(old[..place].iter().rev());
        let back = along(before).0;
        let c = Copied {
            old: (place - back) as u64,
            new: (at - back) as u64,
            len: (back + len) as u64,
        };
        push(&mut found, c);
        at += len;
        (done, expected) = (at, place + len);
    }
    found
}

fn push(found: &mut Vec<Copied>, mut c: Copied) {
    while c.len > 0 {
        let len = c.len.min(LONGEST);
        found.push(Copied { len, ..c });
        c.old += len;
        c.new += len;
        c.len -= len;
    }
}

/// Adds the entries of `.pdata`. They are nothing but addresses, so their
/// bytes say nothing: each is found by where its function went.
fn entries(
    old: &[u8],
    new: &[u8],
    mut guess: Guess,
    sections: &[Section],
    found: &mut Vec<Copied>,
) {
    const ENTRY: usize = 12;
    if !sections.iter().any(|s| s.kind == Kind::Rva) {
        return;
    }
    // what the code says about where the functions went
    for &c in found.iter() {
        let mut truth = &new[c.new as usize..(c.new + c.len) as usize];
        guess.copy(&old[c.old as usize..(c.old + c.len) as usize], c, |part| {
            let (now, rest) = truth.split_at(part.len());
            part.copy_from_slice(now);
            truth = rest;
        });
    }
    for s in sections.iter().filter(|s| s.kind == Kind::Rva) {
        let entry = |at: u64, i: usize| at + (i * ENTRY) as u64;
        let mut places = HashMap::new();
        let was = &old[s.old.offset as usize..][..s.old.len as usize];
        for (i, e) in was.as_chunks::<ENTRY>().0.iter().enumerate() {
            let c = Copied {
                old: entry(s.old.offset, i),
                new: s.new.offset,
                len: ENTRY as u64,
            };
            let first = guess.copy(e, c, |_| {})[..4].to_vec();
            places.entry(first).or_insert(c.old);
        }
        let is = &new[s.new.offset as usize..][..s.new.len as usize];
        let mut run: Option<Copied> = None;
        for (i, e) in is.as_chunks::<ENTRY>().0.iter().enumerate() {
            let new = entry(s.new.offset, i);
            let Some(&old) = places.get(&e[..4]) else {
                continue;
            };
            match &mut run {
                Some(r) if r.new + r.len == new && r.old + r.len == old => r.len += ENTRY as u64,
                _ => {
                    let len = ENTRY as u64;
                    if let Some(r) = run.replace(Copied { old, new, len }) {
                        push(found, r);
                    }
                }
            }
        }
        if let Some(r) = run {
            push(found, r);
        }
    }
    found.sort_unstable_by_key(|c| c.new);
}

// ----- the packages -----------------------------------------------------------

/// Finds the files in a package that has them as they are, in pieces.
/// Returns how many.
fn pieces(package: &[u8], files: &[File], parts: &mut Parts) -> u64 {
    const LEN: usize = 32;
    const APART: usize = 256;
    let mut places = HashMap::new();
    for (f, file) in files.iter().enumerate() {
        for (i, b) in file.new.windows(LEN).enumerate().step_by(APART) {
            if !dull(b) {
                places.entry(b).or_insert((f, i));
            }
        }
    }
    let same = |a: &[u8], b: &[u8]| a.iter().zip(b).take_while(|(a, b)| a == b).count();
    let mut count = 0;
    let (mut done, mut at) = (0, 0);
    let mut last = (0, 0);
    let mut place = 0;
    while at + LEN <= package.len() {
        let now = &package[at..at + LEN];
        // it goes on after a few bytes, as in a cabinet
        let on = files
            .get(last.0)
            .and_then(|f| f.new.get(last.1..last.1 + LEN))
            .filter(|b| count > 0 && at - done <= 16 && *b == now)
            .map(|_| last);
        let Some((f, i)) = on.or_else(|| places.get(now).copied()) else {
            at += 1;
            continue;
        };
        let file = &files[f].new[..];
        let back = (1..=i.min(at - done))
            .take_while(|b| file[i - b] == package[at - b])
            .count();
        let len = back + same(&file[i..], &package[at..]);
        let (mut from, mut to) = (i - back, at - back);
        let end = from + len;
        while from < end {
            let len = (end - from).min(LONGEST as usize);
            put(&mut parts.pieces, (to - done) as u64);
            put(&mut parts.pieces, len as u64);
            put(&mut parts.pieces, f as u64);
            put_place(&mut parts.pieces, from as u64, place);
            parts.around.extend(&package[done..to]);
            (from, to) = (from + len, to + len);
            (done, place) = (to, from as u64);
            count += 1;
        }
        at = done;
        last = (f, end);
    }
    put(&mut parts.pieces, (package.len() - done) as u64);
    parts.around.extend(&package[done..]);
    count
}
