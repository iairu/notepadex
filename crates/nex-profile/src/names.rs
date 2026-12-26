//! The functions and lines of a program that is shipped without its debug
//! information, for the reports of freezes.
//!
//! [`make`] turns the debug information of a finished build into a small
//! table, and [`attach`] puts it behind the program in the same file, where
//! the system does not look (`nex-names`, called by the scripts that make
//! the packages). On a Mac, where a signed program must end where it ends,
//! it is a file of the application. [`Names::of_this_program`] reads it.
//!
//! The table: [`MAGIC`], the length of the rest, and the rest as zlib has it.
//! That is numbers of seven bits a byte: the functions (name and file), the
//! calls (each inside which other one, which function, which line) and the
//! addresses from which on another call runs.

use crate::native::symbols::{self, Kind};
use crate::profile::RawFrame;
use object::{Object as _, ObjectSection as _};
use std::collections::HashMap;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

const MAGIC: &[u8; 8] = b"NEXNAME1";
/// A table larger than this is none.
const MOST: u64 = 256 << 20;
/// The distance of the addresses looked at first. Where two of them differ,
/// the addresses between them are looked at too.
const STEP: u64 = 16;

/// A call: which one it was put into (0: none, else its number + 1), the
/// function and the line.
type Call = (u32, u32, u32);

#[derive(Default, Debug, PartialEq)]
pub struct Names {
    /// Name and file.
    functions: Vec<(String, String)>,
    calls: Vec<Call>,
    /// The address from which on, and the innermost call there (its number
    /// + 1; 0: not known).
    rows: Vec<(u64, u32)>,
}

#[derive(Default)]
struct Maker {
    names: Names,
    functions: HashMap<(String, String), u32>,
    calls: HashMap<Call, u32>,
    last: Vec<RawFrame>,
}

impl Maker {
    /// `frames`, the outermost first, run from `address` on.
    fn row(&mut self, address: u64, frames: &[RawFrame]) {
        if self.last == frames {
            return;
        }
        self.last = frames.to_vec();
        let mut inside = 0;
        for f in frames {
            let function = (f.name.clone(), f.file.clone());
            let n = self.functions.len() as u32;
            let function = *self.functions.entry(function).or_insert_with_key(|f| {
                self.names.functions.push(f.clone());
                n
            });
            let call = (inside, function, f.line);
            let n = self.calls.len() as u32;
            inside = 1 + *self.calls.entry(call).or_insert_with(|| {
                self.names.calls.push(call);
                n
            });
        }
        self.names.rows.push((address, inside));
    }
}

/// What the table has of the calls at an address: the function there, and
/// what of NotepadEX's own was put into it, with the lines. The rest would
/// be nine tenths of the table: the standard library is put into everything.
fn wanted(frames: Vec<RawFrame>) -> Vec<RawFrame> {
    let short = |(i, f): (usize, RawFrame)| {
        let file = short_path(&f.file);
        let ours = file.starts_with("crates/");
        (i == 0 || ours).then(|| RawFrame {
            name: short_name(&f.name),
            line: if ours { f.line } else { 0 },
            file,
            start: 0,
        })
    };
    frames.into_iter().enumerate().filter_map(short).collect()
}

/// The table of the program at `path`, from its debug information.
pub fn make(path: &Path) -> Result<Names, String> {
    let data = std::fs::read(path).map_err(|e| e.to_string())?;
    let file = object::File::parse(&*data).map_err(|e| e.to_string())?;
    let base = symbols::base(&file);
    let mut code: Vec<(u64, u64)> = file
        .sections()
        .filter(|s| s.kind() == object::SectionKind::Text)
        .map(|s| (s.address() - base, s.size()))
        .collect();
    code.sort_unstable();
    symbols::look_up(path, Kind::Memory, |all| {
        let at: &mut dyn FnMut(u64) -> Vec<RawFrame> = &mut |a| wanted(all(a));
        let mut maker = Maker::default();
        for (start, size) in code {
            let end = start + size;
            let mut before = at(start);
            maker.row(start, &before);
            let mut a = start;
            while a < end {
                let next = (a + STEP).min(end);
                let then = if next < end { at(next) } else { Vec::new() };
                between(&mut maker, at, (a, &before), (next, &then));
                (a, before) = (next, then);
            }
        }
        maker.names
    })
    .filter(|n| !n.calls.is_empty())
    .ok_or_else(|| format!("{} has no debug information", path.display()))
}

/// Finds where the calls of `a` end and those of `b` begin.
fn between(
    maker: &mut Maker,
    at: &mut dyn FnMut(u64) -> Vec<RawFrame>,
    a: (u64, &[RawFrame]),
    b: (u64, &[RawFrame]),
) {
    if a.1 == b.1 {
        return;
    }
    if a.0 + 1 >= b.0 {
        maker.row(b.0, b.1);
        return;
    }
    let middle = a.0 + (b.0 - a.0) / 2;
    let frames = at(middle);
    between(maker, at, a, (middle, &frames));
    between(maker, at, (middle, &frames), b);
}

/// A function's name without the types it was made for (`f::<...>`), which
/// can be longer than all the rest.
pub(crate) fn short_name(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    let mut rest = name;
    let mut from = 0;
    while let Some(at) = rest[from..].find('<').map(|i| i + from) {
        let (before, inside) = rest.split_at(at);
        // `<a::B as c::D>::e` begins with a type; `a::<impl b::C>::d` has a
        // part of that name
        let of_a_name = before.ends_with(|c: char| c.is_alphanumeric() || "_}:".contains(c));
        if !of_a_name || inside.starts_with("<impl ") {
            from = at + 1;
            continue;
        }
        let mut depth = 0;
        let end = inside.char_indices().find_map(|(i, c)| {
            // (the one of `->` closes nothing)
            let arrow = c == '>' && inside[..i].ends_with('-');
            depth += i32::from(c == '<') - i32::from(c == '>' && !arrow);
            (depth == 0).then_some(i + 1)
        });
        let Some(end) = end else { break };
        out += before.strip_suffix("::").unwrap_or(before);
        rest = &inside[end..];
        from = 0;
    }
    out + rest
}

/// The path of a source file from its package on: what is before that is a
/// folder of the computer that built it.
pub(crate) fn short_path(path: &str) -> String {
    let path = path.replace('\\', "/");
    if let Some((_, rest)) = path.split_once("/registry/src/") {
        return rest.split_once('/').map_or(rest, |(_, r)| r).to_owned();
    }
    if let Some((_, rest)) = path.split_once("/git/checkouts/") {
        return rest.to_owned();
    }
    if let Some(at) = path.rfind("/library/") {
        return path[at + 1..].to_owned();
    }
    match path.rfind("/crates/") {
        Some(at) => path[at + 1..].to_owned(),
        None if path.starts_with('/') || path.get(1..3) == Some(":/") => {
            path.rsplit('/').next().unwrap_or_default().to_owned()
        }
        None => path,
    }
}

fn put(out: &mut Vec<u8>, mut n: u64) {
    while n >= 0x80 {
        out.push(n as u8 | 0x80);
        n >>= 7;
    }
    out.push(n as u8);
}

/// The difference to the number before, small either way.
fn put_near(out: &mut Vec<u8>, n: u32, before: &mut u32) {
    let d = i64::from(n) - i64::from(*before);
    *before = n;
    put(out, (d << 1 ^ d >> 63) as u64);
}

fn take(from: &mut &[u8]) -> Option<u64> {
    let mut n = 0;
    for shift in (0..64).step_by(7) {
        let (first, rest) = from.split_first()?;
        *from = rest;
        n |= u64::from(first & 0x7f) << shift;
        if first & 0x80 == 0 {
            return Some(n);
        }
    }
    None
}

fn take_near(from: &mut &[u8], before: &mut u32) -> Option<u32> {
    let n = take(from)?;
    let d = (n >> 1) as i64 ^ -((n & 1) as i64);
    *before = u32::try_from(i64::from(*before).checked_add(d)?).ok()?;
    Some(*before)
}

fn take_text(from: &mut &[u8]) -> Option<String> {
    let n = usize::try_from(take(from)?).ok()?;
    let text = std::str::from_utf8(from.get(..n)?).ok()?.to_owned();
    *from = &from[n..];
    Some(text)
}

impl Names {
    /// As it is stored.
    pub fn to_bytes(&self) -> Vec<u8> {
        // each kind of number by itself: they compress better
        let mut parts: [Vec<u8>; 7] = Default::default();
        let [names, files, inside, functions, lines, addresses, calls] = &mut parts;
        for (name, file) in &self.functions {
            for (to, text) in [(&mut *names, name), (&mut *files, file)] {
                put(to, text.len() as u64);
                to.extend_from_slice(text.as_bytes());
            }
        }
        let mut last = Call::default();
        for c in &self.calls {
            put_near(inside, c.0, &mut last.0);
            put_near(functions, c.1, &mut last.1);
            put_near(lines, c.2, &mut last.2);
        }
        let (mut at, mut call) = (0, 0);
        for r in &self.rows {
            put(addresses, r.0 - at);
            at = r.0;
            put_near(calls, r.1, &mut call);
        }
        let mut all = Vec::new();
        for n in [self.functions.len(), self.calls.len(), self.rows.len()] {
            put(&mut all, n as u64);
        }
        for p in &parts {
            put(&mut all, p.len() as u64);
        }
        for p in &parts {
            all.extend_from_slice(p);
        }
        // Not compressed, only in its form: the packages do that better, and
        // the small updates (crates/nex-patch) find what stayed the same.
        let mut zip = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::none());
        let packed = zip.write_all(&all).and_then(|()| zip.finish());
        let packed = packed.unwrap_or_default();
        let mut out = MAGIC.to_vec();
        out.extend_from_slice(&(packed.len() as u64).to_le_bytes());
        out.extend_from_slice(&packed);
        out
    }

    /// Reads a table from where it begins. What is broken is no table.
    pub fn read(mut from: impl Read) -> Option<Names> {
        let mut head = [0; 16];
        from.read_exact(&mut head).ok()?;
        let (magic, len) = head.split_at(8);
        let len = u64::from_le_bytes(len.try_into().ok()?);
        if magic != MAGIC || len > MOST {
            return None;
        }
        let mut all = Vec::new();
        flate2::read::ZlibDecoder::new(from.take(len))
            .take(MOST)
            .read_to_end(&mut all)
            .ok()?;
        let mut rest = &all[..];
        let mut counts = [0u64; 3];
        for c in &mut counts {
            *c = take(&mut rest)?;
        }
        let mut sizes = [0usize; 7];
        for s in &mut sizes {
            *s = usize::try_from(take(&mut rest)?).ok()?;
        }
        let mut parts: [&[u8]; 7] = [&[]; 7];
        for (p, size) in parts.iter_mut().zip(sizes) {
            *p = rest.get(..size)?;
            rest = &rest[size..];
        }
        let [names, files, inside, functions, lines, addresses, calls] = &mut parts;
        let mut out = Names::default();
        for _ in 0..counts[0] {
            out.functions.push((take_text(names)?, take_text(files)?));
        }
        let mut last = Call::default();
        for i in 0..counts[1] {
            let call = (
                take_near(inside, &mut last.0)?,
                take_near(functions, &mut last.1)?,
                take_near(lines, &mut last.2)?,
            );
            // only inside one before it: there is no circle
            if u64::from(call.0) > i || u64::from(call.1) >= counts[0] {
                return None;
            }
            out.calls.push(call);
        }
        let (mut at, mut call) = (0u64, 0);
        for _ in 0..counts[2] {
            at = at.checked_add(take(addresses)?)?;
            let call = take_near(calls, &mut call)?;
            if u64::from(call) > counts[1] {
                return None;
            }
            out.rows.push((at, call));
        }
        Some(out)
    }

    /// The table that this program was shipped with.
    pub fn of_this_program() -> Option<Names> {
        let path = this_program()?;
        if cfg!(target_os = "macos") {
            let file = beside_mac(&path, std::env::consts::ARCH)?;
            return Names::read(std::fs::File::open(file).ok()?);
        }
        let mut file = std::fs::File::open(&path).ok()?;
        let end = end_of_program(&file)?;
        file.seek(SeekFrom::Start(end)).ok()?;
        Names::read(std::io::BufReader::new(file))
    }

    /// The calls at `address`, counted from where the program begins in
    /// memory; the outermost first.
    pub fn at(&self, address: u64) -> Vec<RawFrame> {
        let row = self.rows.partition_point(|r| r.0 <= address);
        let mut call = row.checked_sub(1).map_or(0, |i| self.rows[i].1);
        let mut out = Vec::new();
        while let Some(c) = (call as usize)
            .checked_sub(1)
            .and_then(|i| self.calls.get(i))
        {
            let (name, file) = &self.functions[c.1 as usize];
            out.push(RawFrame {
                name: name.clone(),
                file: file.clone(),
                line: c.2,
                start: 0,
            });
            call = c.0;
        }
        out.reverse();
        out
    }
}

/// The file of this program.
pub(crate) fn this_program() -> Option<PathBuf> {
    // an update may have put another one in its place
    if cfg!(target_os = "linux") {
        return Some("/proc/self/exe".into());
    }
    std::env::current_exe().ok()
}

/// `NotepadEX.app/Contents/Resources/names-<arch>` for the program in
/// `Contents/MacOS`.
fn beside_mac(program: &Path, arch: &str) -> Option<PathBuf> {
    let contents = program.parent()?.parent()?;
    Some(contents.join("Resources").join(format!("names-{arch}")))
}

/// Where the program itself ends in its file. A table follows, and a
/// signature after that.
fn end_of_program(file: &std::fs::File) -> Option<u64> {
    let data = object::ReadCache::new(file);
    let program = object::File::parse(&data).ok()?;
    let parts = program.sections().filter_map(|s| s.file_range());
    let end = parts.map(|(start, size)| start + size).max()?;
    // of a Linux program, the list of its parts is the last thing
    let object::File::Elf64(elf) = &program else {
        return Some(end);
    };
    let head = elf.elf_header();
    let endian = elf.endian();
    let list = head.e_shoff.get(endian)
        + u64::from(head.e_shnum.get(endian)) * u64::from(head.e_shentsize.get(endian));
    Some(end.max(list))
}

/// Puts `names` behind the program at `path`, in place of what is there.
pub fn attach(path: &Path, names: &Names) -> std::io::Result<()> {
    let failed = || std::io::Error::other("not a program");
    let end = end_of_program(&std::fs::File::open(path)?).ok_or_else(failed)?;
    let mut bytes = std::fs::read(path)?;
    bytes.truncate(usize::try_from(end).map_err(|_| failed())?);
    bytes.extend_from_slice(&names.to_bytes());
    // another file: cargo has a second name for this one
    let new = path.with_extension("named");
    std::fs::write(&new, bytes)?;
    std::fs::set_permissions(&new, std::fs::metadata(path)?.permissions())?;
    std::fs::rename(new, path)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(name: &str, file: &str, line: u32) -> RawFrame {
        RawFrame {
            name: name.into(),
            file: file.into(),
            line,
            start: 0,
        }
    }

    #[test]
    fn a_table_comes_back_as_it_was() {
        let mut m = Maker::default();
        let outer = frame("a::outer", "/home/me/x/crates/a/src/lib.rs", 10);
        let inner = frame("b::inner::<u8>", r"C:\x\crates\b\src\b.rs", 7);
        let library = frame("c", "/rustc/abc/library/core/src/c.rs", 7);
        m.row(16, &wanted(vec![outer.clone(), library.clone()]));
        m.row(20, &wanted(vec![outer.clone(), library, inner]));
        m.row(24, &wanted(vec![outer]));
        m.row(30, &[]);
        let stored = m.names.to_bytes();
        let back = Names::read(&stored[..]).unwrap();
        assert_eq!(back, m.names);
        assert!(back.at(15).is_empty());
        assert!(back.at(30).is_empty());
        assert_eq!(back.at(29), [frame("a::outer", "crates/a/src/lib.rs", 10)]);
        assert_eq!(back.at(20)[1], frame("b::inner", "crates/b/src/b.rs", 7));
        // a broken one is refused, never a panic
        for cut in 0..stored.len() {
            assert!(Names::read(&stored[..cut]).is_none());
        }
        for i in 16..stored.len() {
            let mut bad = stored.clone();
            bad[i] ^= 0x55;
            if let Some(n) = Names::read(&bad[..]) {
                n.at(20);
            }
        }
    }

    #[test]
    fn paths_say_nothing_of_the_computer() {
        for (path, short) in [
            ("/rustc/abc/library/std/src/io.rs", "library/std/src/io.rs"),
            ("crates/notepadex/src/app.rs", "crates/notepadex/src/app.rs"),
            ("/home/me/secret/main.c", "main.c"),
            (
                r"D:\a\n\n\crates\nex-core\src\x.rs",
                "crates/nex-core/src/x.rs",
            ),
        ] {
            assert_eq!(short_path(path), short);
        }
    }

    #[test]
    fn names_go_without_types() {
        for (name, short) in [
            ("a::b", "a::b"),
            (
                "a::part::<(), <a::App as b::App>::ui::{closure#0}>::{closure#1}",
                "a::part::{closure#1}",
            ),
            ("a::f::<fn(u8) -> b::<c>>", "a::f"),
            ("<a::App as b::App>::ui", "<a::App as b::App>::ui"),
            ("<a::B<C> as d::E<F>>::g", "<a::B as d::E>::g"),
            (
                "{closure#0}<u16, a::{impl#22}::f::{closure_env#0}<u16>>",
                "{closure#0}",
            ),
            ("a::<impl b::C>::d", "a::<impl b::C>::d"),
            ("a::<b", "a::<b"),
        ] {
            assert_eq!(short_name(name), short);
        }
    }

    /// The test program itself has lines (see Cargo.toml).
    #[test]
    fn finds_functions_of_a_program_and_stays_behind_it() {
        let dir = std::env::temp_dir().join(format!("nex-names-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let program = dir.join("program.exe");
        std::fs::copy(std::env::current_exe().unwrap(), &program).unwrap();
        let mut m = Maker::default();
        m.row(1, &[frame("one", "crates/x.rs", 1)]);
        for _ in 0..2 {
            attach(&program, &m.names).unwrap();
        }
        let mut file = std::fs::File::open(&program).unwrap();
        let end = end_of_program(&file).unwrap();
        file.seek(SeekFrom::Start(end)).unwrap();
        assert_eq!(Names::read(&file).unwrap(), m.names);
        let len = file.metadata().unwrap().len();
        assert_eq!(len, end + m.names.to_bytes().len() as u64);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
