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
    if let Some(found) = pdb_beside(path)
        .filter(|_| kind == Kind::Memory)
        .and_then(|pdb| from_pdb(&pdb, addresses))
    {
        return found;
    }
    from_dwarf(path, kind, addresses).unwrap_or_default()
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

fn from_pdb(pdb: &Path, addresses: &[u64]) -> Option<HashMap<u64, Vec<RawFrame>>> {
    let pdb = pdb_addr2line::pdb::PDB::open(File::open(pdb).ok()?).ok()?;
    let data = pdb_addr2line::ContextPdbData::try_from_pdb(pdb).ok()?;
    let flags = TypeFormatterFlags::default() | TypeFormatterFlags::NO_ARGUMENTS;
    let context = data.make_context_with_formatter_flags(flags).ok()?;
    let mut out = HashMap::new();
    for a in addresses {
        let Some(found) = u32::try_from(*a)
            .ok()
            .and_then(|a| context.find_frames(a).ok()?)
        else {
            continue;
        };
        let frames = found.frames.iter().rev().map(|f| RawFrame {
            name: f.function.as_deref().map(tidy_name).unwrap_or_default(),
            file: f.file.as_deref().unwrap_or("").to_string(),
            line: f.line.unwrap_or(0),
            start: 0,
        });
        out.insert(*a, frames.filter(|f| !f.name.is_empty()).collect());
    }
    Some(out)
}

fn from_dwarf(path: &Path, kind: Kind, addresses: &[u64]) -> Option<HashMap<u64, Vec<RawFrame>>> {
    let loader = addr2line::Loader::new(path).ok()?;
    let segments = match kind {
        Kind::Memory => Vec::new(),
        Kind::File => {
            let data = object::ReadCache::new(File::open(path).ok()?);
            let program = object::File::parse(&data).ok()?;
            let of = program.segments().map(|s| (s.file_range(), s.address()));
            of.collect()
        }
    };
    let mut out = HashMap::new();
    for a in addresses {
        let probe = match kind {
            Kind::Memory => Some(loader.relative_address_base() + a),
            Kind::File => segments
                .iter()
                .find(|((start, size), _)| (*start..start + size).contains(a))
                .map(|((start, _), address)| a - start + address),
        };
        let Some(probe) = probe else { continue };
        let mut frames = Vec::new();
        if let Ok(mut found) = loader.find_frames(probe) {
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
        frames.retain(|f| !f.name.is_empty());
        if frames.is_empty() {
            // no debug information: the name at least
            let name = loader.find_symbol(probe).map(demangled);
            frames.extend(name.map(|name| RawFrame {
                name,
                ..Default::default()
            }));
        }
        frames.reverse();
        if !frames.is_empty() {
            out.insert(*a, frames);
        }
    }
    Some(out)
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
