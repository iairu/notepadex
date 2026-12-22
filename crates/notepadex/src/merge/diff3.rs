//! Three-way merging of lines (or of the words of lines): what two sides
//! changed since their common base, the changes only one of them made taken
//! as they are and the ones both made differently left as conflicts.

use std::ops::Range;

/// Who changed a part of the base.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Who {
    /// Nobody: the three are the same here.
    Same,
    Ours,
    Theirs,
    /// Both, to the same text.
    Both,
    /// Both, differently.
    Conflict,
}

/// A part of the three texts, by its lines in each.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Chunk {
    pub who: Who,
    pub ours: Range<usize>,
    pub base: Range<usize>,
    pub theirs: Range<usize>,
}

/// Every line of a document without its ending. Unlike
/// [`crate::compare::lines`] a final line ending leaves an empty last line,
/// as the editor counts them, so that it is merged like any other line.
pub fn all_lines(doc: &nex_core::Document) -> Vec<String> {
    (0..doc.len_lines()).map(|i| doc.line_text(i)).collect()
}

/// For each item of `base`, the item of `other` it is the same as.
fn matches<T: std::hash::Hash + Eq + Ord>(base: &[T], other: &[T]) -> Vec<Option<usize>> {
    let mut out = vec![None; base.len()];
    for op in similar::capture_diff_slices(similar::Algorithm::Myers, base, other) {
        let (tag, b, o) = op.as_tag_tuple();
        if tag == similar::DiffTag::Equal {
            for (i, j) in b.zip(o) {
                out[i] = Some(j);
            }
        }
    }
    out
}

/// The parts of the three texts, in order. Between two parts somebody
/// changed there is always one that is the same.
pub fn chunks<T: std::hash::Hash + Eq + Ord>(ours: &[T], base: &[T], theirs: &[T]) -> Vec<Chunk> {
    let in_ours = matches(base, ours);
    let in_theirs = matches(base, theirs);
    let mut out: Vec<Chunk> = Vec::new();
    let (mut o, mut b, mut t) = (0, 0, 0);
    loop {
        // the run the three share from here
        let (o0, b0, t0) = (o, b, t);
        while b < base.len() && in_ours[b] == Some(o) && in_theirs[b] == Some(t) {
            (o, b, t) = (o + 1, b + 1, t + 1);
        }
        if b > b0 {
            out.push(Chunk {
                who: Who::Same,
                ours: o0..o,
                base: b0..b,
                theirs: t0..t,
            });
        }
        if o == ours.len() && b == base.len() && t == theirs.len() {
            return out;
        }
        // up to the next item all three have
        let (o1, b1, t1) = (b..base.len())
            .find_map(|i| Some((in_ours[i]?, i, in_theirs[i]?)))
            .unwrap_or((ours.len(), base.len(), theirs.len()));
        let (x, y, z) = (&ours[o..o1], &base[b..b1], &theirs[t..t1]);
        let who = if x == z {
            Who::Both
        } else if z == y {
            Who::Ours
        } else if x == y {
            Who::Theirs
        } else {
            Who::Conflict
        };
        out.push(Chunk {
            who,
            ours: o..o1,
            base: b..b1,
            theirs: t..t1,
        });
        (o, b, t) = (o1, b1, t1);
    }
}

/// The lines two texts share, in order.
pub fn shared(a: &[String], b: &[String]) -> Vec<String> {
    a.iter()
        .zip(matches(a, b))
        .filter_map(|(l, m)| m.map(|_| l.clone()))
        .collect()
}

/// A conflict's lines with the changes of both sides, when they changed
/// different words of it: `a b` changed to `A b` and `a B` is `A B`.
pub fn combine(ours: &[String], base: &[String], theirs: &[String]) -> Option<Vec<String>> {
    if base.is_empty() || ours.is_empty() || theirs.is_empty() {
        return None;
    }
    let (o, b, t) = (ours.join("\n"), base.join("\n"), theirs.join("\n"));
    let (o, b, t) = (
        crate::compare::words(&o),
        crate::compare::words(&b),
        crate::compare::words(&t),
    );
    let mut text = String::new();
    for c in chunks(&o, &b, &t) {
        text.push_str(&match c.who {
            Who::Same | Who::Ours | Who::Both => o[c.ours].concat(),
            Who::Theirs => t[c.theirs].concat(),
            Who::Conflict => return None,
        });
    }
    Some(text.split('\n').map(str::to_string).collect())
}

/// Where the lines of a text are in an edited version of it.
struct Moved {
    ops: Vec<(similar::DiffTag, Range<usize>, Range<usize>)>,
    len: usize,
}

impl Moved {
    fn new(old: &[String], new: &[String]) -> Moved {
        Moved {
            ops: similar::capture_diff_slices(similar::Algorithm::Myers, old, new)
                .into_iter()
                .map(|op| op.as_tag_tuple())
                .collect(),
            len: new.len(),
        }
    }

    /// Where line `i` of the old text starts now.
    fn start(&self, i: usize) -> usize {
        match self.ops.iter().find(|(_, o, _)| o.contains(&i)) {
            Some((similar::DiffTag::Equal, o, n)) => n.start + (i - o.start),
            Some((_, o, n)) => n.start + (i - o.start).min(n.len()),
            None => self.len,
        }
    }

    /// Where it ends.
    fn end(&self, i: usize) -> usize {
        match self.ops.iter().find(|(_, o, _)| o.contains(&i)) {
            Some((similar::DiffTag::Equal, o, n)) => n.start + (i - o.start) + 1,
            Some((_, o, n)) if i + 1 == o.end => n.end,
            Some((_, o, n)) => n.start + (i - o.start + 1).min(n.len()),
            None => self.len,
        }
    }

    /// The lines put before line `i` where nothing else changed.
    fn inserted(&self, i: usize) -> Option<Range<usize>> {
        self.ops
            .iter()
            .find(|(tag, o, _)| *tag == similar::DiffTag::Insert && o.start == i)
            .map(|(_, _, n)| n.clone())
    }

    /// Ranges in order: none before the one above it, none backwards.
    fn tidy(&self, ranges: impl Iterator<Item = Range<usize>>) -> Vec<Range<usize>> {
        let mut floor = 0;
        ranges
            .map(|r| {
                let start = r.start.max(floor).min(self.len);
                floor = r.end.max(start).min(self.len);
                start..floor
            })
            .collect()
    }
}

/// Where the ranges of lines `at` of `old` are in `new`: an edit inside a
/// range changes its length, one beside it moves it.
pub fn follow(old: &[String], new: &[String], at: &[Range<usize>]) -> Vec<Range<usize>> {
    let moved = Moved::new(old, new);
    moved.tidy(at.iter().map(|r| {
        if r.is_empty() {
            // lines put exactly where the range is are its own
            moved.inserted(r.start).unwrap_or_else(|| {
                let p = moved.start(r.start);
                p..p
            })
        } else {
            moved.start(r.start)..moved.end(r.end - 1)
        }
    }))
}

/// What `new` has in the gaps of `frame`, a text it was made from by
/// filling them; a gap is before line `gaps[i]`.
pub fn fillings(frame: &[String], new: &[String], gaps: &[usize]) -> Vec<Range<usize>> {
    let moved = Moved::new(frame, new);
    moved.tidy(gaps.iter().map(|&g| {
        let start = g.checked_sub(1).map_or(0, |i| moved.end(i));
        start..moved.start(g)
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn l(s: &str) -> Vec<String> {
        all_lines(&crate::compare::doc_of(s))
    }

    fn who(o: &str, b: &str, t: &str) -> Vec<Who> {
        chunks(&l(o), &l(b), &l(t))
            .into_iter()
            .map(|c| c.who)
            .collect()
    }

    #[test]
    fn one_side_changes_and_conflicts() {
        use Who::*;
        assert_eq!(who("a\nb", "a\nb", "a\nb"), [Same]);
        assert_eq!(who("A\nb\nc", "a\nb\nc", "a\nb\nC"), [Ours, Same, Theirs]);
        assert_eq!(who("a\nX\nc", "a\nb\nc", "a\nY\nc"), [Same, Conflict, Same]);
        assert_eq!(who("a\nX\nc", "a\nb\nc", "a\nX\nc"), [Same, Both, Same]);
        // added by each at the same place, with no base (add/add)
        assert_eq!(who("x", "", "y"), [Conflict]);
        // one deletes what the other changes
        assert_eq!(who("a\nc", "a\nb\nc", "a\nB\nc"), [Same, Conflict, Same]);
        // the last line ending is merged as a line
        assert_eq!(who("a\n", "a", "a"), [Same, Ours]);
    }

    #[test]
    fn chunks_cover_the_three_texts_in_order() {
        let (o, b, t) = (
            l("1\n2\nx\n4\n5\n6\n6\n"),
            l("1\n2\n3\n4\n5\n6\n"),
            l("0\n1\n3\n4\ny\n6\n7"),
        );
        let list = chunks(&o, &b, &t);
        let (mut i, mut j, mut k) = (0, 0, 0);
        for (n, c) in list.iter().enumerate() {
            assert_eq!((c.ours.start, c.base.start, c.theirs.start), (i, j, k));
            (i, j, k) = (c.ours.end, c.base.end, c.theirs.end);
            if n > 0 {
                assert!(c.who == Who::Same || list[n - 1].who == Who::Same);
            }
        }
        assert_eq!((i, j, k), (o.len(), b.len(), t.len()));
    }

    #[test]
    fn different_words_combine() {
        let c = |o, b, t| combine(&l(o), &l(b), &l(t)).map(|v| v.join("\n"));
        assert_eq!(
            c("fn f(a: u32) {", "fn f(a: u8) {", "pub fn f(a: u8) {").as_deref(),
            Some("pub fn f(a: u32) {")
        );
        assert_eq!(c("x = 2", "x = 1", "x = 3"), None);
        assert_eq!(combine(&l("a"), &[], &l("b")), None);
    }

    #[test]
    fn ranges_follow_edits() {
        let f = |a: &str, b: &str, r: Range<usize>| follow(&l(a), &l(b), &[r])[0].clone();
        // a line added above, inside and below
        assert_eq!(f("a\nb\nc\nd", "0\na\nb\nc\nd", 1..3), 2..4);
        assert_eq!(f("a\nb\nc\nd", "a\nb\n0\nc\nd", 1..3), 1..4);
        assert_eq!(f("a\nb\nc\nd", "a\nb\nc\n0\nd", 1..3), 1..3);
        // changed, and deleted
        assert_eq!(f("a\nb\nc\nd", "a\nX\nY\nZ\nd", 1..3), 1..4);
        assert_eq!(f("a\nb\nc\nd", "a\nd", 1..3), 1..1);
        // lines put back where the range had none
        assert_eq!(f("a\nd", "a\nb\nc\nd", 1..1), 1..3);
        // the whole text gone
        let gone = follow(&l("a\nb\nc"), &l(""), &[0..1, 2..3]);
        assert!(gone[0].end <= gone[1].start && gone[1].end <= 1);
    }
}
