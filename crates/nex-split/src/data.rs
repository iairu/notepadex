//! Which code uses which of the fixed data (tables, fonts, texts), read
//! from the relocations that the linker leaves with `--emit-relocs`.
//!
//! Every address in the code and in the data has a relocation, so what no
//! function of the start can reach is known, not guessed.

use crate::module::Module;
use crate::Result;
use std::collections::HashMap;
use std::ops::Range;
use wasmparser::{KnownCustom, Linking, RelocationType, SymbolFlags, SymbolInfo};

/// A piece of the data that is moved or kept as a whole.
#[derive(Debug, Clone, PartialEq)]
pub struct Piece {
    pub at: Range<u32>,
    /// Constant data. What the program may write to stays in the app.
    pub constant: bool,
    pub name: String,
}

/// The data and who refers to it. Pieces are named by their index.
#[derive(Default)]
pub struct Uses {
    /// In the order of their addresses; none overlaps another.
    pub pieces: Vec<Piece>,
    /// By the name of the function in the linked program.
    pub functions: HashMap<String, Vec<usize>>,
    /// The pieces that a piece points to.
    pub pointers: Vec<Vec<usize>>,
    /// Pieces that are used in a way that is not known.
    pub unknown: Vec<usize>,
}

impl Uses {
    fn piece(&self, address: u32) -> Option<usize> {
        let after = self.pieces.partition_point(|p| p.at.start <= address);
        let i = after.checked_sub(1)?;
        self.pieces[i].at.contains(&address).then_some(i)
    }
}

pub fn uses(linked: &[u8]) -> Result<Uses> {
    let m = Module::read(linked)?;
    let segments = m.segments()?;
    let mut names = Vec::new();
    let mut symbols = Vec::new();
    let mut symbol_names = Vec::new();
    let mut relocations = Vec::new();
    for custom in &m.customs {
        match custom.as_known() {
            KnownCustom::Linking(r) => {
                for part in r.subsections() {
                    match part? {
                        Linking::SegmentInfo(map) => {
                            for s in map {
                                names.push(s?.name);
                            }
                        }
                        Linking::SymbolTable(map) => {
                            for s in map {
                                let s = s?;
                                let name = match s {
                                    SymbolInfo::Data { name, .. } => name,
                                    _ => "",
                                };
                                symbols.push(address(s, &segments));
                                symbol_names.push(name);
                            }
                        }
                        _ => {}
                    }
                }
            }
            KnownCustom::Reloc(r) => relocations.push(r),
            _ => {}
        }
    }
    if symbols.is_empty() || relocations.is_empty() || names.len() != segments.len() {
        return Err("the linked program has no relocations (link it with --emit-relocs)".into());
    }

    // ----- the pieces: the symbols, joined where they overlap
    let constant = |at: u32| {
        segments.iter().zip(&names).any(|((start, bytes), name)| {
            at >= *start && ((at - start) as usize) < bytes.len() && name.starts_with(".rodata")
        })
    };
    let mut ranges: Vec<(Range<u32>, &str)> = symbols
        .iter()
        .zip(&symbol_names)
        .filter_map(|(at, name)| Some((at.clone().filter(|r| !r.is_empty())?, *name)))
        .collect();
    ranges.sort_by_key(|(r, _)| (r.start, r.end));
    let mut uses = Uses::default();
    for (r, name) in ranges {
        match uses.pieces.last_mut() {
            Some(last) if r.start < last.at.end => last.at.end = last.at.end.max(r.end),
            _ => uses.pieces.push(Piece {
                constant: constant(r.start),
                at: r,
                name: name.to_string(),
            }),
        }
    }
    uses.pointers = vec![Vec::new(); uses.pieces.len()];

    // ----- who points where
    let bodies: Vec<Range<usize>> = m
        .bodies
        .iter()
        .map(|b| b.range().start as usize..b.range().end as usize)
        .collect();
    let places: Vec<(Range<usize>, u32)> = (0..segments.len())
        .map(|i| (m.segment_range(i), segments[i].0))
        .collect();
    for r in relocations {
        let section = r.section_index() as usize;
        let (from, in_code) = match section {
            s if s == m.code_at.1 => (m.code_at.0 as usize, true),
            s if s == m.data_at.1 => (m.data_at.0 as usize, false),
            // the debug information
            _ => continue,
        };
        for entry in r.entries() {
            let entry = entry?;
            use RelocationType::*;
            let site = from + entry.offset as usize;
            let value = match entry.ty {
                MemoryAddrLeb | MemoryAddrSleb => padded(&linked[site..site + 5]),
                MemoryAddrI32 => u32::from_le_bytes(linked[site..site + 4].try_into()?),
                MemoryAddrLeb64 | MemoryAddrSleb64 | MemoryAddrI64 | MemoryAddrRelSleb
                | MemoryAddrRelSleb64 | MemoryAddrTlsSleb | MemoryAddrTlsSleb64
                | MemoryAddrLocrelI32 => return Err(format!("a relocation {:?}", entry.ty).into()),
                _ => continue,
            };
            let Some(Some(symbol)) = symbols.get(entry.index as usize) else {
                continue;
            };
            // Both what the symbol says and where the address is: a pointer
            // may be to the end of an object, or before its start.
            let mut to: Vec<usize> = uses.piece(symbol.start).into_iter().collect();
            to.extend(uses.piece(value));
            if symbol.start.wrapping_add(entry.addend as u32) != value {
                // (the linker joins equal strings, so their symbols lie)
                uses.unknown.extend(&to);
            }
            if in_code {
                let i = bodies.partition_point(|b| b.end <= site);
                let f = (m.imported_functions + i) as u32;
                match m.names.get(&f) {
                    Some(name) if bodies.get(i).is_some_and(|b| b.contains(&site)) => uses
                        .functions
                        .entry(name.to_string())
                        .or_default()
                        .extend(to),
                    _ => uses.unknown.extend(to),
                }
            } else {
                let i = places.partition_point(|(r, _)| r.end <= site);
                let holder = places
                    .get(i)
                    .filter(|(r, _)| r.contains(&site))
                    .and_then(|(r, start)| uses.piece(start + (site - r.start) as u32));
                match holder {
                    Some(p) => uses.pointers[p].extend(to),
                    None => uses.unknown.extend(to),
                }
            }
        }
    }
    let lists = uses.functions.values_mut().chain(&mut uses.pointers);
    for list in lists.chain([&mut uses.unknown]) {
        list.sort_unstable();
        list.dedup();
    }
    Ok(uses)
}

/// Where the data of a symbol is.
fn address(symbol: SymbolInfo, segments: &[(u32, &[u8])]) -> Option<Range<u32>> {
    let SymbolInfo::Data {
        flags,
        symbol: Some(s),
        ..
    } = symbol
    else {
        return None;
    };
    if flags.contains(SymbolFlags::ABSOLUTE) {
        return None;
    }
    let start = segments.get(s.index as usize)?.0 + s.offset;
    Some(start..start + s.size)
}

/// A LEB128 number written with all its five bytes, as the linker does.
fn padded(bytes: &[u8]) -> u32 {
    bytes
        .iter()
        .enumerate()
        .fold(0, |n, (i, b)| n | ((*b as u32 & 0x7f) << (7 * i)))
}
