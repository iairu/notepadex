//! The outline of a long text in little memory. A large JSON file has an item
//! for each of its members, half a million of them: as [`OutlineItem`]s they
//! take 200 bytes each, and going through all of them with every key typed
//! takes longer than all the rest.
//!
//! Here they are in chunks, whose places are told from where the chunk
//! begins: an edit moves the chunks after it as they are. The items around a
//! place are looked for in the chunks near it. The few that are long, and may
//! end in another chunk, are in a list of their own.

use crate::outline::{symbols_containing, OutlineItem};
use crate::sections::{now, Edit};
use std::cmp::Reverse;
use std::ops::Range;

/// Items of a chunk at most.
const FULL: usize = 256;

/// Items from this length (bytes) on are not in the chunks. It is less than
/// that of any item others are looked for in ([`crate::sections`]).
const TALL: usize = if cfg!(test) { 2 << 10 } else { 12 << 10 };

/// An item of a chunk.
#[derive(Debug, Clone, PartialEq)]
struct Small {
    /// From the start of the chunk.
    start: u32,
    len: u32,
    /// From the start of the item.
    name: u32,
    name_len: u32,
    /// Where its text begins in that of the chunk; it ends with the next.
    text: u32,
    /// The part of its text that is the name.
    bold: (u16, u16),
    depth: u16,
    /// There is more about it in the list of the chunk.
    more: bool,
}

/// What most items lack.
#[derive(Debug, Clone, PartialEq)]
struct More {
    item: u32,
    names: Vec<Range<usize>>,
    /// Both from the start of the item, which is after the annotation.
    body: Option<(u32, u32)>,
    annotation: Option<(u32, u32)>,
}

#[derive(Debug, Clone, Default, PartialEq)]
struct Chunk {
    /// Where the first item begins.
    start: usize,
    /// The first byte and the last one of anything in it.
    reach: Range<usize>,
    items: Vec<Small>,
    more: Vec<More>,
    text: String,
}

impl Chunk {
    /// Adds an item after the others. False when it does not fit.
    fn push(&mut self, i: &OutlineItem) -> bool {
        if self.items.is_empty() {
            self.start = i.range.start;
            self.reach = i.range.clone();
        }
        let start = i.range.start;
        let Some(place) = start.checked_sub(self.start).map(u32::try_from) else {
            return false;
        };
        let (Ok(place), true) = (place, self.items.len() < FULL) else {
            return false;
        };
        let back = |r: &Range<usize>| (r.start.wrapping_sub(start) as u32, r.len() as u32);
        let bold = match &i.name_ranges[..] {
            [one] => u16::try_from(one.start)
                .ok()
                .zip(u16::try_from(one.end).ok()),
            _ => None,
        };
        let more = bold.is_none() || i.body.is_some() || i.annotation.is_some();
        if more {
            self.more.push(More {
                item: self.items.len() as u32,
                names: match bold {
                    Some(_) => Vec::new(),
                    None => i.name_ranges.clone(),
                },
                body: i.body.as_ref().map(back),
                annotation: i.annotation.as_ref().map(back),
            });
        }
        self.items.push(Small {
            start: place,
            len: i.range.len() as u32,
            name: i.name_range.start.wrapping_sub(start) as u32,
            name_len: i.name_range.len() as u32,
            text: self.text.len() as u32,
            bold: bold.unwrap_or_default(),
            depth: i.depth.min(usize::from(u16::MAX)) as u16,
            more,
        });
        self.text.push_str(&i.text);
        let begin = i.annotation.as_ref().map_or(start, |a| a.start);
        self.reach.start = self.reach.start.min(begin);
        self.reach.end = self.reach.end.max(i.range.end).max(i.name_range.end);
        true
    }

    fn items(&self) -> impl Iterator<Item = OutlineItem> + '_ {
        let mut more = self.more.iter().peekable();
        self.items.iter().enumerate().map(move |(n, i)| {
            let start = self.start + i.start as usize;
            // (what is before the item wraps around)
            let place = |(from, len): (u32, u32)| {
                let from = start.wrapping_add_signed(from as i32 as isize);
                from..from + len as usize
            };
            let next = self.items.get(n + 1).map(|i| i.text as usize);
            let text = i.text as usize..next.unwrap_or(self.text.len());
            let more = more.next_if(|m| i.more && m.item as usize == n);
            let names = more.filter(|m| !m.names.is_empty() || i.bold == (0, 0));
            let bold = usize::from(i.bold.0)..usize::from(i.bold.1);
            OutlineItem {
                depth: usize::from(i.depth),
                range: place((0, i.len)),
                name_range: place((i.name, i.name_len)),
                text: self.text[text].to_string(),
                name_ranges: names
                    .map_or_else(|| std::iter::once(bold).collect(), |m| m.names.clone()),
                body: more.and_then(|m| m.body).map(place),
                annotation: more.and_then(|m| m.annotation).map(place),
            }
        })
    }

    fn shrink(&mut self) {
        self.items.shrink_to_fit();
        self.more.shrink_to_fit();
        self.text.shrink_to_fit();
    }

    /// Moves it as it is.
    fn shift(&mut self, by: usize) {
        self.start = self.start.wrapping_add(by);
        self.reach.start = self.reach.start.wrapping_add(by);
        self.reach.end = self.reach.end.wrapping_add(by);
    }
}

/// The items of an outline, in the order of the text.
#[derive(Debug, Clone, Default)]
pub struct Outlined {
    chunks: Vec<Chunk>,
    /// No item in the chunks is longer.
    longest: usize,
    tall: Vec<OutlineItem>,
}

impl PartialEq for Outlined {
    /// Whether the items are the same, whatever chunks they are in.
    fn eq(&self, other: &Outlined) -> bool {
        self.len() == other.len() && self.to_vec() == other.to_vec()
    }
}

impl FromIterator<OutlineItem> for Outlined {
    fn from_iter<I: IntoIterator<Item = OutlineItem>>(items: I) -> Outlined {
        let mut out = Outlined::default();
        items.into_iter().for_each(|i| out.push(i, false));
        out.shrink();
        out
    }
}

/// The order of items: the outer ones first.
fn order(i: &OutlineItem) -> (usize, Reverse<usize>, usize) {
    (i.range.start, Reverse(i.range.end), i.depth)
}

fn sorted(mut items: Vec<OutlineItem>) -> Vec<OutlineItem> {
    items.sort_by_key(order);
    items
}

impl Outlined {
    /// Adds an item after the others; `open` when its end is not known yet.
    pub(crate) fn push(&mut self, item: OutlineItem, open: bool) {
        if open
            || item.range.len() >= TALL
            || item.annotation.as_ref().is_some_and(|a| a.len() >= TALL)
        {
            self.tall.push(item);
            return;
        }
        self.longest = self.longest.max(item.range.len());
        if !self.chunks.last_mut().is_some_and(|c| c.push(&item)) {
            if let Some(c) = self.chunks.last_mut() {
                c.shrink();
            }
            let mut chunk = Chunk::default();
            chunk.push(&item);
            self.chunks.push(chunk);
        }
    }

    pub(crate) fn shrink(&mut self) {
        if let Some(c) = self.chunks.last_mut() {
            c.shrink();
        }
        self.chunks.shrink_to_fit();
        self.tall.shrink_to_fit();
    }

    /// How many items there are.
    pub fn len(&self) -> usize {
        self.tall.len() + self.chunks.iter().map(|c| c.items.len()).sum::<usize>()
    }

    pub fn is_empty(&self) -> bool {
        self.tall.is_empty() && self.chunks.is_empty()
    }

    /// All of the items.
    pub fn to_vec(&self) -> Vec<OutlineItem> {
        let mut out = Vec::with_capacity(self.len());
        out.extend(self.tall.iter().cloned());
        out.extend(self.chunks.iter().flat_map(Chunk::items));
        sorted(out)
    }

    /// The items around byte `at`: see [`symbols_containing`].
    pub fn containing(&self, at: usize) -> Vec<OutlineItem> {
        let (start, end) = (at.saturating_sub(1), at + 1);
        // (the chunks are in the order of their items, and what is in one
        // reaches no further than a short item does)
        let last = |c: &Chunk| {
            c.items
                .last()
                .map_or(c.start, |i| c.start + i.start as usize)
        };
        let first = self
            .chunks
            .partition_point(|c| last(c) + self.longest < start);
        let near = self.chunks[first..].iter().take_while(|c| c.start <= end);
        let near = near.filter(|c| c.reach.end >= start).flat_map(Chunk::items);
        let tall = self
            .tall
            .iter()
            .filter(|i| i.range.end >= start && i.range.start <= end);
        let items = sorted(tall.cloned().chain(near).collect());
        symbols_containing(&items, at)
            .into_iter()
            .cloned()
            .collect()
    }

    /// Tells the item that begins at `start`, its name at `name`, where it
    /// ends. False when there is none.
    pub(crate) fn close(
        &mut self,
        start: usize,
        name: usize,
        end: usize,
        body: Option<usize>,
    ) -> bool {
        let same = |i: &&mut OutlineItem| i.range.start == start && i.name_range.start == name;
        let Some(item) = self.tall.iter_mut().find(same) else {
            return false;
        };
        item.range.end = end.max(item.name_range.end);
        if let Some(b) = &mut item.body {
            b.end = body.unwrap_or(end).max(b.start);
        }
        true
    }

    /// The items that begin in `range` and end after it, the outer ones
    /// first.
    pub(crate) fn over_end(&self, range: &Range<usize>) -> impl Iterator<Item = &OutlineItem> {
        let (start, end) = (range.start, range.end);
        let from = self.tall.partition_point(|i| i.range.start < start);
        let here = self.tall[from..].iter();
        let here = here.take_while(move |i| i.range.start < end);
        here.filter(move |i| i.range.end > end)
    }

    /// Moves everything along with edits of the text.
    pub(crate) fn follow(&mut self, edits: &[Edit]) {
        let (Some((first, _)), Some((last, new))) = (edits.first(), edits.last()) else {
            return;
        };
        let (first, last, by) = (first.start, last.end, new.end.wrapping_sub(last.end));
        let moved = |r: &mut Range<usize>| *r = now(edits, r.start)..now(edits, r.end);
        let follow = |i: &mut OutlineItem| {
            if i.range.end > first {
                moved(&mut i.range);
                moved(&mut i.name_range);
                i.body.iter_mut().for_each(moved);
                i.annotation.iter_mut().for_each(moved);
            }
        };
        self.tall.iter_mut().for_each(follow);
        for c in &mut self.chunks {
            if c.reach.end <= first {
                continue;
            }
            if c.reach.start > last {
                c.shift(by);
                continue;
            }
            let old = std::mem::take(c);
            for mut i in old.items() {
                follow(&mut i);
                self.longest = self.longest.max(i.range.len());
                // (as many as before, and none of them moves before another)
                c.push(&i);
            }
            c.shrink();
        }
    }

    /// Puts `new` in the place of the items that begin in `range`.
    pub(crate) fn put(&mut self, new: Outlined, range: &Range<usize>) {
        let first = self.tall.partition_point(|i| i.range.start < range.start);
        let last = self.tall.partition_point(|i| i.range.start < range.end);
        self.tall.splice(first..last, new.tall);
        self.longest = self.longest.max(new.longest);
        // the chunks with some of them, and what else is in those
        let after = |c: &Chunk| {
            c.items
                .last()
                .map_or(c.start, |i| c.start + i.start as usize)
        };
        let first = self.chunks.partition_point(|c| after(c) < range.start);
        let last = self.chunks.partition_point(|c| c.start < range.end);
        let last = last.max(first);
        let old = &self.chunks[first..last];
        let rest = |keep: &dyn Fn(usize) -> bool| -> Vec<OutlineItem> {
            let items = old.iter().flat_map(Chunk::items);
            items.filter(|i| keep(i.range.start)).collect()
        };
        let mut between = Outlined::default();
        let before = rest(&|at| at < range.start);
        before.into_iter().for_each(|i| between.push_short(i));
        between.chunks.extend(new.chunks);
        let mut after = Outlined::default();
        let behind = rest(&|at| at >= range.end);
        behind.into_iter().for_each(|i| after.push_short(i));
        between.chunks.extend(after.chunks);
        join(&mut between.chunks);
        self.chunks.splice(first..last, between.chunks);
    }

    /// [`push`](Self::push) for one that was in a chunk.
    fn push_short(&mut self, item: OutlineItem) {
        if !self.chunks.last_mut().is_some_and(|c| c.push(&item)) {
            let mut chunk = Chunk::default();
            chunk.push(&item);
            self.chunks.push(chunk);
        }
    }

    /// About how many bytes it takes.
    pub fn weight(&self) -> usize {
        let chunk = |c: &Chunk| {
            c.items.capacity() * size_of::<Small>()
                + c.more.capacity() * size_of::<More>()
                + c.text.capacity()
        };
        self.chunks.capacity() * size_of::<Chunk>()
            + self.chunks.iter().map(chunk).sum::<usize>()
            + self.tall.len() * (size_of::<OutlineItem>() + 96)
    }
}

/// Makes one chunk of small ones next to each other: edits leave them.
fn join(chunks: &mut Vec<Chunk>) {
    let mut out: Vec<Chunk> = Vec::with_capacity(chunks.len());
    for c in chunks.drain(..) {
        match out.last_mut() {
            Some(o) if o.items.len() + c.items.len() <= FULL / 2 => {
                c.items().for_each(|i| {
                    o.push(&i);
                });
            }
            _ => out.push(c),
        }
    }
    out.iter_mut().for_each(Chunk::shrink);
    *chunks = out;
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Groups of items of `size` bytes from byte `at` on, each with some in it.
    fn groups(at: usize, count: usize, size: usize) -> Vec<OutlineItem> {
        let item = |depth: usize, range: Range<usize>, n: usize| OutlineItem {
            depth,
            name_range: range.start + 1..range.start + 3,
            text: format!("fn ä{n}"),
            name_ranges: match n % 7 {
                0 => vec![0..2, 3..5],
                1 => Vec::new(),
                _ => std::iter::once(3..5).collect(),
            },
            body: n.is_multiple_of(3).then(|| range.start + 4..range.end - 1),
            annotation: n
                .is_multiple_of(5)
                .then(|| range.start - 2..range.start - 1),
            range,
        };
        let mut out = Vec::new();
        for n in 0..count {
            // some are long
            let size = if n % 40 == 3 { size + TALL } else { size };
            let at = out.last().map_or(at, |i: &OutlineItem| i.range.end) + 20;
            out.push(item(0, at..at + size, n));
            out.push(item(1, at + 5..at + 25, n + 1));
            out.push(item(1, at + 30..at + size, n + 2));
        }
        // (the last one of a group ends with it)
        out
    }

    /// The same as a list of items has.
    fn check(outlined: &Outlined, items: &[OutlineItem], len: usize) {
        assert!(outlined.to_vec() == items);
        assert_eq!(outlined.len(), items.len());
        for at in (0..len + 40).step_by(len / 300) {
            let around: Vec<_> = symbols_containing(items, at).into_iter().cloned().collect();
            assert_eq!(outlined.containing(at), around, "at {at}");
        }
    }

    #[test]
    fn it_is_what_a_list_would_be() {
        let mut items = groups(10, 1000, 60);
        let mut outlined: Outlined = items.iter().cloned().collect();
        let len = |items: &[OutlineItem]| items.last().unwrap().range.end;
        check(&outlined, &items, len(&items));
        assert!(outlined.weight() < 80 * items.len());

        // typed at the start, in the middle, at the end, and all over
        let middle = items[1500].range.start + 2;
        let places = [
            vec![3],
            vec![middle],
            vec![len(&items)],
            (100..60_000).step_by(700).collect(),
        ];
        for places in places {
            let edits: Vec<Edit> = (places.iter().enumerate())
                .map(|(n, &at)| (at..at, at + n * 9..at + n * 9 + 9))
                .collect();
            outlined.follow(&edits);
            for i in &mut items {
                let moved = |r: &mut Range<usize>| *r = now(&edits, r.start)..now(&edits, r.end);
                moved(&mut i.range);
                moved(&mut i.name_range);
                i.body.iter_mut().for_each(moved);
                i.annotation.iter_mut().for_each(moved);
            }
            check(&outlined, &items, len(&items));
        }

        // others in the place of some, again and again
        for n in 0..60 {
            let first = n * 45;
            let range = items[first].range.start..items[first + 6].range.start;
            let new: Vec<_> = items[first..first + 6]
                .iter()
                .filter(|i| i.depth == 0 || n % 2 == 0)
                .cloned()
                .collect();
            outlined.put(new.iter().cloned().collect(), &range);
            items.splice(first..first + 6, new);
            assert!(outlined.to_vec() == items, "{n}");
        }
        check(&outlined, &items, len(&items));
        assert!(outlined.chunks.len() < 60, "{}", outlined.chunks.len());
    }
}
