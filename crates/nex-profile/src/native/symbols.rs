//! The functions and lines at the addresses of a program.

use crate::profile::RawFrame;
use object::{Object as _, ObjectSegment as _};
use pdb_addr2line::TypeFormatterFlags;
use std::collections::HashMap;
use std::fs::File;
use std::path::{Path, PathBuf};

/// How an address in a program is written.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(windows), allow(dead_code))]
pub enum Kind {
    /// From the start of its file.
    File,
    /// From where the program is in memory.
    Memory,
}

/// The calls at each address, the outermost first: several where functions
/// were put into others. Addresses without any are left out.
pub fn find(path: &Path, kind: Kind, addresses: &[u64]) -> HashMap<u64, Vec<RawFrame>> {
    look_up(path, kind, |at| {
        addresses
            .iter()
            .map(|a| (*a, at(*a)))
            .filter(|(_, f)| !f.is_empty())
            .collect()
    })
    .unwrap_or_default()
}

/// Reads the debug information of the program at `path` and lets `ask` look
/// addresses up in it. None when it can't be read.
pub fn look_up<R>(
    path: &Path,
    kind: Kind,
    ask: impl FnOnce(&mut dyn FnMut(u64) -> Vec<RawFrame>) -> R,
) -> Option<R> {
    if let Some(pdb) = pdb_beside(path).filter(|_| kind == Kind::Memory) {
        let data = File::open(pdb).ok().and_then(|f| {
            let pdb = pdb_addr2line::pdb::PDB::open(f).ok()?;
            pdb_addr2line::ContextPdbData::try_from_pdb(pdb).ok()
        });
        let flags = TypeFormatterFlags::default() | TypeFormatterFlags::NO_ARGUMENTS;
        if let Some(context) = data
            .as_ref()
            .and_then(|d| d.make_context_with_formatter_flags(flags).ok())
        {
            return Some(ask(&mut |a| in_pdb(&context, a)));
        }
    }
    let dwarf = Dwarf::open(path, kind)?;
    Some(ask(&mut |a| dwarf.frames(a)))
}

/// Whether the program has more than the names of its functions.
pub fn has_lines(path: &Path) -> bool {
    pdb_beside(path).is_some()
        || File::open(path).ok().is_some_and(|f| {
            let data = object::ReadCache::new(f);
            let file = object::File::parse(&data);
            file.is_ok_and(|f| f.section_by_name(".debug_line").is_some())
        })
}

/// Where the program for this processor is in its file: a Mac's may hold
/// one for each kind of Mac.
pub fn own_part<'a, R: object::ReadRef<'a>>(data: R) -> Option<(u64, u64)> {
    use object::read::macho::{FatArch as _, MachOFatFile32};
    let Ok(fat) = MachOFatFile32::parse(data) else {
        return Some((0, data.len().ok()?));
    };
    let own = if cfg!(target_arch = "aarch64") {
        object::Architecture::Aarch64
    } else {
        object::Architecture::X86_64
    };
    let part = fat.arches().iter().find(|a| a.architecture() == own)?;
    Some(part.file_range())
}

/// The debug information that Microsoft's linker writes beside a program,
/// or where the program says that it was written.
fn pdb_beside(path: &Path) -> Option<PathBuf> {
    let is_pdb =
        |p: &Path| p.is_file() && p.extension().is_some_and(|e| e.eq_ignore_ascii_case("pdb"));
    let beside = path.with_extension("pdb");
    if is_pdb(&beside) {
        return Some(beside);
    }
    let file = File::open(path).ok()?;
    let data = object::ReadCache::new(file);
    let program = object::File::parse(&data).ok()?;
    let info = program.pdb_info().ok()??;
    let named = PathBuf::from(String::from_utf8_lossy(info.path()).into_owned());
    // Cargo's programs in deps have a hash in their names, and only a
    // name is said with /PDBALTPATH
    let near = path.with_file_name(named.file_name()?);
    [named, near].into_iter().find(|p| is_pdb(p))
}

fn in_pdb(context: &pdb_addr2line::Context<'_, '_>, address: u64) -> Vec<RawFrame> {
    let found = u32::try_from(address)
        .ok()
        .and_then(|a| context.find_frames(a).ok()?);
    let Some(found) = found else {
        return Vec::new();
    };
    let frames = found.frames.iter().rev().map(|f| RawFrame {
        name: f.function.as_deref().map(demangled).unwrap_or_default(),
        file: f.file.as_deref().unwrap_or("").to_string(),
        line: f.line.unwrap_or(0),
        start: 0,
    });
    frames.filter(|f| !f.name.is_empty()).collect()
}

/// Where the program wants to begin in memory.
pub fn base<'a>(program: &impl object::Object<'a>) -> u64 {
    // (for a Mac's, `object` says 0)
    let text = program
        .segments()
        .find(|s| matches!(s.name(), Ok(Some("__TEXT"))));
    text.map_or(program.relative_address_base(), |s| s.address())
}

struct Dwarf {
    loader: addr2line::Loader,
    base: u64,
    /// The parts of the file and where they are in memory, for
    /// [`Kind::File`].
    segments: Option<Vec<((u64, u64), u64)>>,
}

impl Dwarf {
    fn open(path: &Path, kind: Kind) -> Option<Dwarf> {
        let loader = addr2line::Loader::new(path).ok()?;
        let data = object::ReadCache::new(File::open(path).ok()?);
        let program = object::File::parse(&data).ok()?;
        let segments = match kind {
            Kind::Memory => None,
            Kind::File => {
                let of = program.segments().map(|s| (s.file_range(), s.address()));
                Some(of.collect())
            }
        };
        Some(Dwarf {
            base: base(&program),
            loader,
            segments,
        })
    }

    fn frames(&self, a: u64) -> Vec<RawFrame> {
        let probe = match &self.segments {
            None => Some(self.base + a),
            Some(segments) => segments
                .iter()
                .find(|((start, size), _)| (*start..start + size).contains(&a))
                .map(|((start, _), address)| a - start + address),
        };
        let Some(probe) = probe else {
            return Vec::new();
        };
        let mut frames = Vec::new();
        if let Ok(mut found) = self.loader.find_frames(probe) {
            while let Ok(Some(f)) = found.next() {
                let name = f.function.as_ref().and_then(|n| n.demangle().ok());
                let place = f.location.as_ref();
                frames.push(RawFrame {
                    name: name.map(|n| tidy_name(&n)).unwrap_or_default(),
                    file: place.and_then(|l| l.file).unwrap_or("").to_string(),
                    line: place.and_then(|l| l.line).unwrap_or(0),
                    start: 0,
                });
            }
        }
        // Of the function itself, not of those put into it, the symbol has
        // the whole name. With line tables only, the debug information has
        // but the last part, or nothing.
        if frames.last().is_none_or(|f| !f.name.contains("::")) {
            if let Some(name) = self.loader.find_symbol(probe).map(demangled) {
                match frames.last_mut() {
                    Some(f) if f.name.is_empty() || name.contains("::") => f.name = name,
                    Some(_) => {}
                    None => frames.push(RawFrame {
                        name,
                        ..Default::default()
                    }),
                }
            }
        }
        frames.retain(|f| !f.name.is_empty());
        frames.reverse();
        frames
    }
}

fn demangled(name: &str) -> String {
    tidy_name(&addr2line::demangle_auto(name.into(), None))
}

/// A name without what only the compiler needs: the hash of Rust's.
pub fn tidy_name(name: &str) -> String {
    let hash = |h: &str| h.len() == 16 && h.bytes().all(|b| b.is_ascii_hexdigit());
    match name.rsplit_once("::h") {
        Some((rest, h)) if hash(h) => rest.to_string(),
        _ => name.to_string(),
    }
}

/// An address in a program: which one, and where in it.
pub type At = (usize, u64);

/// Puts the functions in place of addresses. `stacks` have the outermost
/// call first; `known` names an address that has no debug information.
pub fn resolve(
    raw: &mut crate::Raw,
    programs: &[PathBuf],
    kind: Kind,
    stacks: &[(Vec<Option<At>>, f64, u64)],
    known: &HashMap<At, String>,
) {
    let mut wanted: Vec<Vec<u64>> = vec![Vec::new(); programs.len()];
    for at in stacks.iter().flat_map(|(s, ..)| s).flatten() {
        wanted[at.0].push(at.1);
    }
    // each program is read by itself, and big ones take a while
    let mut found: Vec<HashMap<u64, Vec<RawFrame>>> = Vec::new();
    std::thread::scope(|scope| {
        let reading: Vec<_> = programs
            .iter()
            .zip(&mut wanted)
            .map(|(p, a)| {
                a.sort_unstable();
                a.dedup();
                scope.spawn(move || match a.is_empty() {
                    true => HashMap::new(),
                    false => find(p, kind, a),
                })
            })
            .collect();
        // (a broken file ends its thread, not the profile)
        found.extend(reading.into_iter().map(|t| t.join().unwrap_or_default()));
    });
    let mut ids: HashMap<Option<At>, Vec<u32>> = HashMap::new();
    for (stack, seconds, samples) in stacks {
        let mut out = Vec::new();
        for at in stack {
            let frames = ids.entry(*at).or_insert_with(|| {
                let found = at.and_then(|(p, a)| found[p].get(&a));
                if let Some(f) = found.filter(|f| !f.is_empty()) {
                    return f.iter().map(|f| raw.frame(f.clone())).collect();
                }
                let program = at.and_then(|(p, _)| programs[p].file_name());
                let name = at
                    .and_then(|at| known.get(&at).cloned())
                    .or_else(|| program.map(|p| format!("({})", p.to_string_lossy())))
                    .unwrap_or_else(|| "(unknown)".into());
                vec![raw.frame(RawFrame {
                    name,
                    ..Default::default()
                })]
            });
            for f in frames.iter() {
                // the functions of a library without names are one
                let unnamed = raw.frames[*f as usize].name.starts_with('(');
                if !(unnamed && out.last() == Some(f)) {
                    out.push(*f);
                }
            }
        }
        raw.add(out, *seconds, *samples);
    }
}
