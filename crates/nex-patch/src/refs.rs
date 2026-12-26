//! What an address in a program becomes when the code around it moved.
//!
//! A few new lines of code move everything behind them, and with it every
//! call and every pointer in the program changes: hundreds of thousands of
//! small differences that say nothing new. The parts that a new version
//! took over from the old one are known before its bytes are ([`Moves`]), so
//! both sides can work out what most of these addresses have become. Only
//! where that is wrong does the patch carry a difference.
//!
//! This is a guess on both sides, never more: the same old bytes and the same
//! moves give the same guess, and that is all that has to hold. Changing the
//! guess changes the format (see [`crate::MAGIC`]).

use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use std::ops::Range;

/// What is in a part of a program.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Kind {
    /// x86-64 instructions.
    Code,
    /// Constants and tables: pointers, and jump tables into the code.
    Data,
    /// Addresses from the start of the program, 4 bytes each (`.pdata`).
    Rva,
    /// ARM64 instructions.
    Arm,
}

/// A part of the program, in the old version and in the new one.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Section {
    pub kind: Kind,
    pub old: Place,
    pub new: Place,
}

/// Where a section is in the file and in memory.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Place {
    pub offset: u64,
    pub len: u64,
    pub address: u64,
    /// In memory it can be longer than in the file.
    pub memory: u64,
}

impl Place {
    pub(crate) fn has(&self, offset: u64) -> bool {
        offset >= self.offset && offset - self.offset < self.len
    }

    fn holds(&self, address: u64) -> bool {
        address >= self.address && address - self.address < self.memory
    }
}

/// Bytes that the new version has from the old one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Copied {
    pub old: u64,
    pub new: u64,
    pub len: u64,
}

/// Where everything went.
pub struct Moves {
    /// Where addresses in memory begin that `Kind::Rva` leaves out, in the
    /// old version and in the new one.
    base: (u64, u64),
    sections: Vec<Section>,
    /// By the old place; they do not overlap.
    copied: Vec<Copied>,
}

impl Moves {
    pub fn new(base: (u64, u64), mut sections: Vec<Section>, copies: &[Copied]) -> Moves {
        sections.sort_by_key(|s| s.old.offset);
        // What was taken over more than once went where most of it went.
        let mut order: Vec<Copied> = copies.to_vec();
        order.sort_by_key(|c| (std::cmp::Reverse(c.len), c.new));
        let mut taken: BTreeMap<u64, Copied> = BTreeMap::new();
        for c in order {
            let mut at = c.old;
            let end = c.old + c.len;
            while at < end {
                let before = taken.range(..=at).next_back();
                if let Some((_, t)) = before.filter(|(_, t)| t.old + t.len > at) {
                    at = t.old + t.len;
                    continue;
                }
                let next = taken.range(at..).next().map_or(end, |(s, _)| end.min(*s));
                let part = Copied {
                    old: at,
                    new: c.new + (at - c.old),
                    len: next - at,
                };
                taken.insert(at, part);
                at = next;
            }
        }
        Moves {
            base,
            sections,
            copied: taken.into_values().collect(),
        }
    }

    /// The address in the new version of what was at `address`.
    fn moved(&self, address: u64) -> Option<u64> {
        let s = self.sections.iter().find(|s| s.old.holds(address))?;
        let within = address.wrapping_sub(s.old.address);
        let straight = s.new.address.wrapping_add(within);
        if within >= s.old.len {
            return Some(straight);
        }
        let offset = s.old.offset.wrapping_add(within);
        let i = self.copied.partition_point(|c| c.old <= offset);
        let near = |c: &&Copied| s.old.has(c.old) && s.new.has(c.new);
        let c = i.checked_sub(1).map(|i| &self.copied[i]).filter(near);
        let Some(c) = c.or(self.copied.get(i).filter(near)) else {
            return Some(straight);
        };
        let new = c.new.wrapping_add(offset.wrapping_sub(c.old));
        Some(new.wrapping_sub(s.new.offset).wrapping_add(s.new.address))
    }
}

/// Copies parts of the old version, and guesses the addresses in them.
pub struct Guess {
    moves: Moves,
    /// Where addresses really went, as far as was seen: what is used in one
    /// place is mostly used in others too.
    seen: HashMap<u64, u64>,
}

/// One part that is being copied: what it was, what it becomes, and up to
/// where that is settled.
struct Work<'a, F> {
    was: &'a [u8],
    is: Vec<u8>,
    done: usize,
    settle: F,
}

impl<F: FnMut(&mut [u8])> Work<'_, F> {
    fn settle(&mut self, to: usize) {
        if to > self.done {
            (self.settle)(&mut self.is[self.done..to]);
            self.done = to;
        }
    }

    /// Writes a guess, and returns what is really there.
    fn put32(&mut self, at: usize, guess: u32) -> u32 {
        if at < self.done {
            return read32(&self.is, at);
        }
        self.is[at..at + 4].copy_from_slice(&guess.to_le_bytes());
        self.settle(at + 4);
        read32(&self.is, at)
    }
}

impl Guess {
    pub fn new(moves: Moves) -> Guess {
        Guess {
            moves,
            seen: HashMap::new(),
        }
    }

    /// Where the address `old` probably went.
    fn target(&self, old: u64) -> Option<u64> {
        let seen = self.seen.get(&old).copied();
        seen.or_else(|| self.moves.moved(old))
    }

    /// `was`, the bytes of `c` in the old version, as they are in the new
    /// one. `settle` gets the guess for all of them, a few at a time and in
    /// order, and makes it right: the next guesses are made from that.
    pub fn copy(&mut self, was: &[u8], c: Copied, settle: impl FnMut(&mut [u8])) -> Vec<u8> {
        let mut w = Work {
            was,
            is: was.to_vec(),
            done: 0,
            settle,
        };
        for i in 0..self.moves.sections.len() {
            let s = self.moves.sections[i];
            // the part of the bytes that is in this section
            let from = s.old.offset.max(c.old);
            let to = (s.old.offset.saturating_add(s.old.len)).min(c.old + was.len() as u64);
            if from >= to {
                continue;
            }
            // the addresses of the first byte of all
            let here = c.old.wrapping_sub(s.old.offset).wrapping_add(s.old.address);
            let there = c.new.wrapping_sub(s.new.offset).wrapping_add(s.new.address);
            let part = (from - c.old) as usize..(to - c.old) as usize;
            match s.kind {
                Kind::Code => self.code(&mut w, part, here, there),
                Kind::Data => self.data(&mut w, part, here, there),
                Kind::Rva => self.rva(&mut w, part, here),
                Kind::Arm => self.arm(&mut w, part, here, there),
            }
        }
        w.settle(was.len());
        w.is
    }

    fn code<F: FnMut(&mut [u8])>(
        &mut self,
        w: &mut Work<F>,
        part: Range<usize>,
        here: u64,
        there: u64,
    ) {
        let was = &w.was[part.clone()];
        references(was, |at| {
            let value = read32(was, at) as i32 as i64 as u64;
            let at = part.start + at;
            let end = at as u64 + 4;
            let old = here.wrapping_add(end).wrapping_add(value);
            let Some(new) = self.target(old) else {
                return false;
            };
            let end = there.wrapping_add(end);
            let real = w.put32(at, new.wrapping_sub(end) as u32);
            self.seen
                .insert(old, end.wrapping_add(real as i32 as i64 as u64));
            true
        });
    }

    fn data<F: FnMut(&mut [u8])>(
        &mut self,
        w: &mut Work<F>,
        part: Range<usize>,
        here: u64,
        there: u64,
    ) {
        let b = w.was;
        let number = |at: usize| read32(b, at) as i32 as i64;
        let mut at =
            part.start + (here.wrapping_add(part.start as u64).wrapping_neg() & 3) as usize;
        let first = at;
        while at + 4 <= part.end {
            let old = here.wrapping_add(at as u64);
            if old & 7 == 0 && at + 8 <= part.end {
                let value = u64::from_le_bytes(b[at..at + 8].try_into().unwrap());
                // a small number is hardly an address
                if let Some(new) = (value >= 0x1_0000).then(|| self.target(value)).flatten() {
                    w.put32(at, new as u32);
                    w.put32(at + 4, (new >> 32) as u32);
                    let real = u64::from_le_bytes(w.is[at..at + 8].try_into().unwrap());
                    self.seen.insert(value, real);
                    at += 8;
                    continue;
                }
            }
            // Tables of how far code is from the table, which begins a
            // little before. The numbers beside each other are alike.
            let value = number(at);
            let alike = |at: usize| (1..0x1_0000).contains(&(number(at) - value).abs());
            let target = old.wrapping_add(value as u64);
            let code = |s: &Section| s.kind == Kind::Code && s.old.holds(target);
            if value.abs() > 0x1000
                && (at + 8 <= part.end && alike(at + 4) || at >= first + 4 && alike(at - 4))
                && self.moves.sections.iter().any(code)
            {
                if let Some(new) = self.moves.moved(target) {
                    let there = there.wrapping_add(at as u64);
                    w.put32(at, new.wrapping_sub(there) as u32);
                }
            }
            at += 4;
        }
    }

    fn rva<F: FnMut(&mut [u8])>(&mut self, w: &mut Work<F>, part: Range<usize>, here: u64) {
        let (was, is) = self.moves.base;
        let mut at =
            part.start + (here.wrapping_add(part.start as u64).wrapping_neg() & 3) as usize;
        while at + 4 <= part.end {
            let old = was.wrapping_add(read32(w.was, at) as u64);
            if let Some(new) = self.target(old) {
                let real = w.put32(at, new.wrapping_sub(is) as u32);
                self.seen.insert(old, is.wrapping_add(real as u64));
            }
            at += 4;
        }
    }

    fn arm<F: FnMut(&mut [u8])>(
        &mut self,
        w: &mut Work<F>,
        part: Range<usize>,
        here: u64,
        there: u64,
    ) {
        let mut at =
            part.start + (here.wrapping_add(part.start as u64).wrapping_neg() & 3) as usize;
        while at + 4 <= part.end {
            let i = read32(w.was, at);
            let (old, new) = (here.wrapping_add(at as u64), there.wrapping_add(at as u64));
            if let Some(far) = arm::branch(i) {
                let old = old.wrapping_add(far);
                if let Some(to) = self.target(old) {
                    let real = w.put32(at, arm::with_branch(i, to.wrapping_sub(new)));
                    if let Some(far) = arm::branch(real) {
                        self.seen.insert(old, new.wrapping_add(far));
                    }
                }
            } else if let Some(page) = arm::page(i, old) {
                // the rest of the address is mostly in the next instruction
                let add = (at + 8 <= part.end)
                    .then(|| read32(w.was, at + 4))
                    .filter(|&n| arm::is_add(n));
                let old = page.wrapping_add(add.map_or(0, arm::rest));
                if let Some(to) = self.target(old) {
                    let real = w.put32(at, arm::with_page(i, to, new));
                    if let (Some(add), Some(page)) = (add, arm::page(real, new)) {
                        let real = w.put32(at + 4, arm::with_rest(add, to));
                        self.seen.insert(old, page.wrapping_add(arm::rest(real)));
                        at += 4;
                    }
                }
            }
            at += 4;
        }
    }
}

/// The ARM64 instructions that have an address in them.
pub(crate) mod arm {
    /// `b`, `bl`: how far it jumps.
    pub fn branch(i: u32) -> Option<u64> {
        (i & 0x7c00_0000 == 0x1400_0000).then_some(((i << 6) as i32 >> 4) as i64 as u64)
    }

    pub fn with_branch(i: u32, far: u64) -> u32 {
        i & 0xfc00_0000 | (far >> 2) as u32 & 0x03ff_ffff
    }

    /// `adrp` at `here`: the page of 4 KB that it means.
    pub fn page(i: u32, here: u64) -> Option<u64> {
        let pages = (i >> 5 & 0x7_ffff) << 2 | i >> 29 & 3;
        let far = ((pages << 11) as i32 >> 11) as i64;
        let page = (here & !0xfff).wrapping_add((far << 12) as u64);
        (i & 0x9f00_0000 == 0x9000_0000).then_some(page)
    }

    pub fn with_page(i: u32, to: u64, here: u64) -> u32 {
        let far = (to >> 12).wrapping_sub(here >> 12) as u32;
        i & 0x9f00_001f | (far & 3) << 29 | (far >> 2 & 0x7_ffff) << 5
    }

    /// `add x, x, #n`
    pub fn is_add(i: u32) -> bool {
        i & 0xffc0_0000 == 0x9100_0000
    }

    pub fn rest(i: u32) -> u64 {
        u64::from(i >> 10 & 0xfff)
    }

    pub fn with_rest(i: u32, to: u64) -> u32 {
        i & !(0xfff << 10) | ((to & 0xfff) as u32) << 10
    }
}

/// Finds what looks like an x86-64 instruction with an address in it, as a
/// distance from its end, and calls `each` with the place of the 4 bytes. It
/// says whether they were one.
pub(crate) fn references(b: &[u8], mut each: impl FnMut(usize) -> bool) {
    let mut at = 0;
    while at + 5 <= b.len() {
        let field = match b[at] {
            // call, jmp
            0xe8 | 0xe9 => Some(at + 1),
            // jump if
            0x0f if b[at + 1] & 0xf0 == 0x80 => Some(at + 2),
            // [rip + n]
            m if m & 0xc7 == 0x05 && at > 0 && takes_memory(b, at) => Some(at + 1),
            _ => None,
        };
        at = match field {
            Some(f) if f + 4 <= b.len() && each(f) => f + 4,
            _ => at + 1,
        };
    }
}

/// Whether the byte before `at` can be an instruction whose operands the
/// byte at `at` describes.
fn takes_memory(b: &[u8], at: usize) -> bool {
    let two = at >= 2 && b[at - 2] == 0x0f;
    let vex = at >= 3 && b[at - 3] == 0xc5 || at >= 4 && b[at - 4] == 0xc4;
    two || vex
        || matches!(
            b[at - 1],
            0x8b | 0x8d | 0x89 | 0x88 | 0x8a | 0x38..=0x3b | 0x80 | 0x81 | 0x83
                | 0xc6 | 0xc7 | 0xf6 | 0xf7 | 0xff | 0x00..=0x03 | 0x30..=0x33
                | 0x20..=0x23 | 0x08..=0x0b | 0x28..=0x2b | 0x84..=0x87 | 0x63 | 0x69 | 0x6b
        )
}

fn read32(b: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(b[at..at + 4].try_into().unwrap())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 0x100 bytes more before the second half of the code, and the data
    /// moved with it.
    fn moved(kind: Kind) -> (Moves, Copied) {
        let place = |offset, len, address| Place {
            offset,
            len,
            address,
            memory: len,
        };
        let sections = vec![
            Section {
                kind,
                old: place(0, 0x1000, 0x40_0000),
                new: place(0, 0x1100, 0x40_0000),
            },
            Section {
                kind: Kind::Data,
                old: place(0x1000, 0x1000, 0x50_0000),
                new: place(0x1100, 0x1000, 0x50_2000),
            },
        ];
        let copied = |old, new, len| Copied { old, new, len };
        let first = copied(0, 0, 0x800);
        let copies = [
            first,
            copied(0x800, 0x900, 0x800),
            copied(0x1000, 0x1100, 0x1000),
        ];
        (Moves::new((0, 0), sections, &copies), first)
    }

    fn numbers(b: &[u8]) -> Vec<u32> {
        let all = b.as_chunks().0.iter();
        all.map(|b| u32::from_le_bytes(*b)).collect()
    }

    #[test]
    fn follows_calls_and_constants() {
        let (moves, c) = moved(Kind::Code);
        // call 0x400a00; lea rax, [rip + n] of 0x500010
        let mut was = vec![0xe8];
        was.extend(0x9fbu32.to_le_bytes());
        was.extend([0x48, 0x8d, 0x05]);
        was.extend((0x10_0010u32 - 12).to_le_bytes());
        let is = Guess::new(moves).copy(&was, c, |_| {});
        assert_eq!(is[1..5], 0xafbu32.to_le_bytes());
        assert_eq!(is[8..12], (0x10_2010u32 - 12).to_le_bytes());
        assert_eq!(is[5..8], was[5..8]);
    }

    #[test]
    fn follows_arm_calls_and_constants() {
        let (moves, c) = moved(Kind::Arm);
        // bl 0x400a00; adrp x0 and add x0, x0 of 0x500010
        let was: Vec<u8> = [0x9400_0280u32, 0x9000_0800, 0x9100_4000]
            .iter()
            .flat_map(|i| i.to_le_bytes())
            .collect();
        let is = Guess::new(moves).copy(&was, c, |_| {});
        assert_eq!(numbers(&is), [0x9400_02c0, 0xd000_0800, 0x9100_4000]);
    }

    /// What was wrong once is right the next time.
    #[test]
    fn learns_where_things_went() {
        let (moves, c) = moved(Kind::Code);
        let call = |from: u32, to: u32| (to - from - 5).to_le_bytes();
        let mut was = vec![0xe8];
        was.extend(call(0, 0xa00));
        was.push(0xe8);
        was.extend(call(5, 0xa00));
        let truth = [call(0, 0xc00), call(5, 0xc00)];
        let mut wrong = 0;
        let mut at = 0;
        let is = Guess::new(moves).copy(&was, c, |part| {
            for b in part {
                let (n, i) = (at / 5, at % 5);
                if i > 0 && *b != truth[n][i - 1] {
                    *b = truth[n][i - 1];
                    wrong += 1;
                }
                at += 1;
            }
        });
        assert_eq!(is[6..10], truth[1]);
        assert_eq!(wrong, 1);
    }
}
