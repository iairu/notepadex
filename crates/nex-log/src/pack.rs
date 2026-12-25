//! Logs nobody looks at, packed (LZ4): a fifth of the memory or less.
//! [`Merged::pack`] and [`Packed::unpack`] take a moment for a long log and
//! may run on any thread. What comes back is the same in every way.

use super::{Line, LineId, Merged, Source};
use crate::parse::Level;

/// Bytes are packed in blocks of this many.
const BLOCK: usize = 1 << 20;

/// Packed bytes.
#[derive(Default)]
struct Blocks(Vec<Box<[u8]>>);

impl Blocks {
    fn of(bytes: &[u8]) -> Blocks {
        let pack = |b: &[u8]| lz4_flex::compress_prepend_size(b).into_boxed_slice();
        Blocks(bytes.chunks(BLOCK).map(pack).collect())
    }

    fn bytes(&self) -> Vec<u8> {
        let blocks = self.0.iter().map(|b| {
            let block = lz4_flex::block::uncompressed_size(b);
            block.expect("packed by Blocks::of")
        });
        let mut out = vec![0; blocks.clone().map(|(len, _)| len).sum()];
        let mut at = 0;
        for (_, b) in blocks {
            let len = lz4_flex::block::decompress_into(b, &mut out[at..]);
            at += len.expect("packed by Blocks::of");
        }
        out
    }

    fn size(&self) -> usize {
        self.0.iter().map(|b| b.len()).sum()
    }
}

/// Numbers, each written as how much it is more than the one before:
/// neighbours differ little, and in the same way.
#[derive(Default)]
struct Numbers {
    out: Vec<u8>,
    last: i64,
}

impl Numbers {
    fn push(&mut self, n: i64) {
        let more = n.wrapping_sub(self.last);
        self.last = n;
        // small ones, also those below 0, in few bytes
        let mut z = ((more << 1) ^ (more >> 63)) as u64;
        while z >= 0x80 {
            self.out.push(z as u8 | 0x80);
            z >>= 7;
        }
        self.out.push(z as u8);
    }

    fn pack(all: impl Iterator<Item = i64>) -> Blocks {
        let mut n = Numbers::default();
        all.for_each(|x| n.push(x));
        Blocks::of(&n.out)
    }

    fn unpack(from: &Blocks) -> Vec<i64> {
        let (mut all, mut last, mut z, mut shift) = (Vec::new(), 0i64, 0u64, 0);
        for b in from.bytes() {
            z |= u64::from(b & 0x7F) << shift;
            shift += 7;
            if b < 0x80 {
                last = last.wrapping_add((z >> 1) as i64 ^ -((z & 1) as i64));
                all.push(last);
                (z, shift) = (0, 0);
            }
        }
        all
    }
}

struct PackedSource {
    text: Blocks,
    starts: Blocks,
    keys: Blocks,
    kinds: Blocks,
    /// Without text and lines.
    rest: Source,
}

impl PackedSource {
    fn new(mut s: Source) -> PackedSource {
        let lines = std::mem::take(&mut s.lines);
        let kind = |l: &Line| l.level as u8 | u8::from(l.continues) << 4 | u8::from(l.stamped) << 5;
        let kinds: Vec<u8> = lines.iter().map(kind).collect();
        PackedSource {
            text: Blocks::of(std::mem::take(&mut s.text).as_bytes()),
            starts: Numbers::pack(lines.iter().map(|l| l.start as i64)),
            keys: Numbers::pack(lines.iter().map(|l| l.key)),
            kinds: Blocks::of(&kinds),
            rest: s,
        }
    }

    fn unpack(self) -> Source {
        let level = |k: u8| {
            let level = Level::ALL.into_iter().find(|l| *l as u8 == k & 0xF);
            level.expect("packed from a level")
        };
        // somebody waits for it: at the same time
        let (text, starts, keys) = std::thread::scope(|s| {
            let starts = s.spawn(|| Numbers::unpack(&self.starts));
            let keys = s.spawn(|| Numbers::unpack(&self.keys));
            let text = String::from_utf8(self.text.bytes());
            let numbers = |n: std::thread::ScopedJoinHandle<Vec<i64>>| n.join().expect("numbers");
            (
                text.expect("packed from a str"),
                numbers(starts),
                numbers(keys),
            )
        });
        let lines = starts.into_iter().zip(keys).zip(self.kinds.bytes());
        Source {
            text,
            lines: lines
                .map(|((start, key), k)| Line {
                    start: start as usize,
                    key,
                    level: level(k),
                    continues: k & 0x10 != 0,
                    stamped: k & 0x20 != 0,
                })
                .collect(),
            ..self.rest
        }
    }

    fn size(&self) -> usize {
        self.text.size() + self.starts.size() + self.keys.size() + self.kinds.size()
    }
}

/// A list of lines: the logs they are of, and their numbers.
struct PackedIds(Blocks, Blocks);

impl PackedIds {
    fn new(ids: Vec<LineId>) -> PackedIds {
        PackedIds(
            Numbers::pack(ids.iter().map(|id| i64::from(id.source))),
            Numbers::pack(ids.iter().map(|id| i64::from(id.line))),
        )
    }

    fn unpack(&self) -> Vec<LineId> {
        let lines = Numbers::unpack(&self.1);
        let both = Numbers::unpack(&self.0).into_iter().zip(lines);
        both.map(|(source, line)| LineId {
            source: source as u16,
            line: line as u32,
        })
        .collect()
    }

    fn size(&self) -> usize {
        self.0.size() + self.1.size()
    }
}

/// [`Merged`] logs, packed.
pub struct Packed {
    sources: Vec<PackedSource>,
    order: PackedIds,
    visible: PackedIds,
    /// Without sources and lists.
    rest: Merged,
}

impl Merged {
    pub fn pack(mut self) -> Packed {
        let sources = std::mem::take(&mut self.sources);
        Packed {
            sources: sources.into_iter().map(PackedSource::new).collect(),
            order: PackedIds::new(std::mem::take(&mut self.order)),
            visible: PackedIds::new(std::mem::take(&mut self.visible)),
            rest: self,
        }
    }

    /// About how much memory it takes.
    pub fn size(&self) -> usize {
        let lists = self.order.capacity() + self.visible.capacity();
        let lines = |s: &Source| s.lines.capacity() * size_of::<Line>();
        lists * size_of::<LineId>()
            + (self.sources.iter())
                .map(|s| s.text.capacity() + lines(s))
                .sum::<usize>()
    }
}

impl Packed {
    pub fn unpack(self) -> Merged {
        Merged {
            order: self.order.unpack(),
            visible: self.visible.unpack(),
            sources: self.sources.into_iter().map(PackedSource::unpack).collect(),
            ..self.rest
        }
    }

    /// About how much memory it takes.
    pub fn size(&self) -> usize {
        self.sources.iter().map(PackedSource::size).sum::<usize>()
            + self.order.size()
            + self.visible.size()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::View;
    use crate::rules::{Filter, Pattern};
    use crate::tail::parse_text;

    #[test]
    fn numbers_come_back() {
        let all = [0, 1, -1, 5, i64::MIN / 2, i64::MAX, i64::MIN, 300, 301];
        let packed = Numbers::pack(all.into_iter());
        assert_eq!(Numbers::unpack(&packed), all);
        assert!(Numbers::unpack(&Numbers::pack([].into_iter())).is_empty());
    }

    #[test]
    fn logs_come_back_as_they_were() {
        let mut a = String::from("before any time\n");
        for n in 0..30_000 {
            let (m, s) = (n / 60 % 60, n % 60);
            let level = ["INFO", "ERROR", "WARN", "", "FATAL", "DEBUG", "TRACE"][n % 7];
            a += &format!(
                "2026-12-21 {:02}:{m:02}:{s:02} {level} žádost {n}\n",
                n / 3600
            );
            if n % 100 == 1 {
                a += "  at frame\n";
            }
        }
        let mut m = Merged::default();
        for text in [&a[..], "no times\n\tat all\n", ""] {
            let s = m.add_source();
            m.append(s, &parse_text(text, 1_800_000_000, 0), false);
        }
        m.set_shift(1, 5);
        m.set_view(View {
            filters: vec![Filter {
                pattern: Pattern::new("7", false, false),
                exclude: true,
                enabled: true,
            }],
            ..View::default()
        });
        // in the middle of applying the filter
        m.work(5_000);
        let of = |m: &Merged| {
            let lines: Vec<_> = (m.order.iter())
                .map(|id| (m.text(*id).to_string(), m.level(*id), m.time(*id)))
                .collect();
            let kinds: Vec<_> = (m.order.iter())
                .map(|id| (m.stamped(*id), m.continues(*id)))
                .collect();
            let lists = (m.order.clone(), m.visible.clone());
            (lines, kinds, lists, m.done, m.revision, m.counts())
        };
        let (before, size) = (of(&m), m.size());
        let packed = m.pack();
        assert!(packed.size() * 5 < size, "{} of {size}", packed.size());
        let mut m = packed.unpack();
        assert!(of(&m) == before);
        // and it goes on
        m.append(0, &parse_text("2026-12-22 INFO last\n", 0, 0), false);
        while m.work(5_000) {}
        assert_eq!(m.text(*m.visible().last().unwrap()), "2026-12-22 INFO last");
    }
}
