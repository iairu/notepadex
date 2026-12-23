//! Three-way merge of a text that two devices changed at the same time.
//!
//! Works on the bytes of the documents, line by line, so that whatever
//! neither side touched (encoding, byte order mark, line endings) stays
//! exactly as it was.

use similar::{Algorithm, DiffOp};
use std::ops::Range;

/// Larger documents are not merged, and no copy of them is kept for it.
pub const MAX_MERGE_BYTES: usize = 4 * 1024 * 1024;

/// More changed lines than this are not compared: it would take too long
/// (in the browser the page waits meanwhile).
const MAX_CHANGED_LINES: usize = if cfg!(target_arch = "wasm32") {
    4_000
} else {
    50_000
};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Kind {
    /// The same bytes in every encoding below but UTF-16.
    Ascii,
    Utf8,
    /// A code page.
    Ansi,
    Utf16Le,
    Utf16Be,
}

/// How the bytes are to be split into lines; `None` when they are no text.
fn kind(bytes: &[u8]) -> Option<Kind> {
    let utf16 = match bytes {
        [0xFF, 0xFE, ..] => Some(Kind::Utf16Le),
        [0xFE, 0xFF, ..] => Some(Kind::Utf16Be),
        _ => None,
    };
    if let Some(kind) = utf16 {
        let text = bytes.len().is_multiple_of(2) && !bytes.as_chunks::<2>().0.contains(&[0, 0]);
        return text.then_some(kind);
    }
    if bytes.contains(&0) {
        None
    } else if bytes.is_ascii() {
        Some(Kind::Ascii)
    } else if std::str::from_utf8(bytes).is_ok() {
        Some(Kind::Utf8)
    } else {
        Some(Kind::Ansi)
    }
}

/// The encoding all three have in common.
fn common_kind(versions: [&[u8]; 3]) -> Option<Kind> {
    let mut common = Kind::Ascii;
    for (i, bytes) in versions.into_iter().enumerate() {
        let kind = kind(bytes)?;
        if i == 0 || (common == Kind::Ascii && matches!(kind, Kind::Utf8 | Kind::Ansi)) {
            common = kind;
        } else if kind != common
            && !(kind == Kind::Ascii && matches!(common, Kind::Utf8 | Kind::Ansi))
        {
            return None;
        }
    }
    Some(common)
}

/// The lines with their line endings (CR LF, LF or CR).
fn lines(bytes: &[u8], kind: Kind) -> Vec<&[u8]> {
    let width = if matches!(kind, Kind::Utf16Le | Kind::Utf16Be) {
        2
    } else {
        1
    };
    let is = |at: usize, c: u8| match kind {
        Kind::Utf16Le => bytes.get(at..at + 2) == Some(&[c, 0]),
        Kind::Utf16Be => bytes.get(at..at + 2) == Some(&[0, c]),
        _ => bytes.get(at) == Some(&c),
    };
    let mut out = Vec::new();
    let mut start = 0;
    let mut at = 0;
    while at < bytes.len() {
        let end = at + width;
        if is(at, b'\n') || (is(at, b'\r') && !is(end, b'\n')) {
            out.push(&bytes[start..end]);
            start = end;
        }
        at = end;
    }
    if start < bytes.len() {
        out.push(&bytes[start..]);
    }
    out
}

/// Lines of the common ancestor and what one side has in their place.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Hunk {
    base: Range<usize>,
    new: Range<usize>,
}

fn hunks(base: &[&[u8]], new: &[&[u8]]) -> Option<Vec<Hunk>> {
    let head = base.iter().zip(new).take_while(|(a, b)| a == b).count();
    let tail = base[head..]
        .iter()
        .rev()
        .zip(new[head..].iter().rev())
        .take_while(|(a, b)| a == b)
        .count();
    let old_mid = &base[head..base.len() - tail];
    let new_mid = &new[head..new.len() - tail];
    if old_mid.len().max(new_mid.len()) > MAX_CHANGED_LINES {
        return None;
    }
    // A comparison that is cut short is coarser, not wrong: at worst the
    // changes count as overlapping.
    #[cfg(not(target_arch = "wasm32"))]
    let deadline = std::time::Instant::now().checked_add(std::time::Duration::from_secs(1));
    #[cfg(target_arch = "wasm32")]
    let deadline = None;
    let ops = similar::capture_diff_slices_deadline(Algorithm::Myers, old_mid, new_mid, deadline);
    let mut out: Vec<Hunk> = Vec::new();
    for op in ops {
        if matches!(op, DiffOp::Equal { .. }) {
            continue;
        }
        let (b, n) = (op.old_range(), op.new_range());
        let hunk = Hunk {
            base: b.start + head..b.end + head,
            new: n.start + head..n.end + head,
        };
        match out.last_mut() {
            Some(last) if last.base.end == hunk.base.start && last.new.end == hunk.new.start => {
                last.base.end = hunk.base.end;
                last.new.end = hunk.new.end;
            }
            _ => out.push(hunk),
        }
    }
    Some(out)
}

/// Both change the same lines, or insert at the same place (where nobody
/// can tell which comes first).
fn overlap(a: &Range<usize>, b: &Range<usize>) -> bool {
    match (a.is_empty(), b.is_empty()) {
        (true, true) => a.start == b.start,
        (true, false) => b.start < a.start && a.start < b.end,
        (false, true) => a.start < b.start && b.start < a.end,
        (false, false) => a.start < b.end && b.start < a.end,
    }
}

/// `base` with the changes of both sides, or `None` when they touch the
/// same lines, or the documents are not text of one encoding.
pub fn merge_text(base: &[u8], ours: &[u8], theirs: &[u8]) -> Option<Vec<u8>> {
    if ours == theirs || theirs == base {
        return Some(ours.to_vec());
    }
    if ours == base {
        return Some(theirs.to_vec());
    }
    if [base, ours, theirs]
        .iter()
        .any(|b| b.len() > MAX_MERGE_BYTES)
    {
        return None;
    }
    let kind = common_kind([base, ours, theirs])?;
    let (base, ours, theirs) = (lines(base, kind), lines(ours, kind), lines(theirs, kind));
    let (a, b) = (hunks(&base, &ours)?, hunks(&base, &theirs)?);
    let mut out = Vec::new();
    let mut at = 0;
    let (mut i, mut j) = (0, 0);
    loop {
        let (hunk, new) = match (a.get(i), b.get(j)) {
            (None, None) => break,
            (Some(x), Some(y)) if overlap(&x.base, &y.base) => {
                // The same change on both sides counts once.
                if x.base != y.base || ours[x.new.clone()] != theirs[y.new.clone()] {
                    return None;
                }
                i += 1;
                j += 1;
                (x, &ours)
            }
            (Some(x), Some(y)) if (y.base.start, y.base.end) < (x.base.start, x.base.end) => {
                j += 1;
                (y, &theirs)
            }
            (Some(x), _) => {
                i += 1;
                (x, &ours)
            }
            (None, Some(y)) => {
                j += 1;
                (y, &theirs)
            }
        };
        out.extend(base[at..hunk.base.start].iter().copied());
        out.extend(new[hunk.new.clone()].iter().copied());
        at = hunk.base.end;
    }
    out.extend(base[at..].iter().copied());
    Some(out.concat())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn merge(base: &str, ours: &str, theirs: &str) -> Option<String> {
        let one = merge_text(base.as_bytes(), ours.as_bytes(), theirs.as_bytes());
        // Neither side is special.
        let other = merge_text(base.as_bytes(), theirs.as_bytes(), ours.as_bytes());
        assert_eq!(one, other);
        one.map(|b| String::from_utf8(b).unwrap())
    }

    #[test]
    fn changes_of_different_lines_are_put_together() {
        let base = "1\n2\n3\n4\n5\n";
        assert_eq!(
            merge(base, "one\n2\n3\n4\n5\n", "1\n2\n3\n4\nfive\n").as_deref(),
            Some("one\n2\n3\n4\nfive\n")
        );
        // Lines next to each other.
        assert_eq!(
            merge(base, "1\ntwo\n3\n4\n5\n", "1\n2\nthree\n4\n5\n").as_deref(),
            Some("1\ntwo\nthree\n4\n5\n")
        );
        // Inserted, deleted, appended.
        assert_eq!(
            merge(base, "0\n1\n2\n3\n4\n5\n", "1\n2\n4\n5\n6\n").as_deref(),
            Some("0\n1\n2\n4\n5\n6\n")
        );
        // Inserted right before and right after a changed line.
        assert_eq!(
            merge(base, "1\n2\nnew\n3\n4\n5\n", "1\n2\nthree\n4\n5\n").as_deref(),
            Some("1\n2\nnew\nthree\n4\n5\n")
        );
        assert_eq!(
            merge(base, "1\n2\n3\nnew\n4\n5\n", "1\n2\nthree\n4\n5\n").as_deref(),
            Some("1\n2\nthree\nnew\n4\n5\n")
        );
    }

    #[test]
    fn changes_of_the_same_lines_are_not() {
        assert_eq!(merge("1\n2\n3\n", "1\nx\n3\n", "1\ny\n3\n"), None);
        // Inserted at the same place.
        assert_eq!(merge("1\n2\n", "1\na\n2\n", "1\nb\n2\n"), None);
        // Changed here, deleted there.
        assert_eq!(merge("1\n2\n3\n", "1\nx\n3\n", "1\n3\n"), None);
        // Inserted into lines that the other side deleted.
        assert_eq!(merge("1\n2\n3\n4\n", "1\n2\nx\n3\n4\n", "1\n4\n"), None);
        // The end of a text without a last line break.
        assert_eq!(merge("1", "1\na", "1\nb"), None);
    }

    #[test]
    fn the_same_change_counts_once() {
        assert_eq!(
            merge("1\n2\n3\n", "1\nx\n3\n", "1\nx\n3\n4\n").as_deref(),
            Some("1\nx\n3\n4\n")
        );
        assert_eq!(merge("1\n", "2\n", "2\n").as_deref(), Some("2\n"));
        assert_eq!(merge("1\n", "1\n", "2\n").as_deref(), Some("2\n"));
    }

    #[test]
    fn line_endings_and_encodings_stay() {
        assert_eq!(
            merge("1\r\n2\r\n3", "x\r\n2\r\n3", "1\r\n2\r\n3\r\n4").as_deref(),
            Some("x\r\n2\r\n3\r\n4")
        );
        assert_eq!(
            merge("1\r2\r3\r", "x\r2\r3\r", "1\r2\ry\r").as_deref(),
            Some("x\r2\ry\r")
        );
        // UTF-16, with characters that have a line feed byte in them.
        for be in [false, true] {
            let utf16 = |s: &str| -> Vec<u8> {
                std::iter::once(0xFEFF)
                    .chain(s.encode_utf16())
                    .flat_map(|u| if be { u.to_be_bytes() } else { u.to_le_bytes() })
                    .collect()
            };
            assert_eq!(
                merge_text(
                    &utf16("1\r\n\u{0a05}\u{050a}\r\n3\r\n"),
                    &utf16("1\r\n\u{0a05}\u{050a}\r\nž\r\n"),
                    &utf16("ab\r\n\u{0a05}\u{050a}\r\n3\r\n"),
                ),
                Some(utf16("ab\r\n\u{0a05}\u{050a}\r\nž\r\n"))
            );
        }
        // A code page.
        assert_eq!(
            merge_text(b"1\n2\n3\n", b"\xe9\n2\n3\n", b"1\n2\n\xe8\n"),
            Some(b"\xe9\n2\n\xe8\n".to_vec())
        );
        // One side typed UTF-8, the other a code page: together they
        // would be neither.
        assert_eq!(
            merge_text(b"1\n2\n3\n", b"\xe9\n2\n3\n", "1\n2\né\n".as_bytes()),
            None
        );
        // Saved with another encoding on one side.
        assert_eq!(
            merge_text(b"1\n2\n3\n", b"\xff\xfe1\0\n\0", b"1\n2\nx\n"),
            None
        );
    }

    #[test]
    fn binary_files_are_not_merged() {
        assert_eq!(
            merge_text(b"1\n\0\n3\n", b"x\n\0\n3\n", b"1\n\0\ny\n"),
            None
        );
    }

    #[test]
    fn large_documents_do_not_take_forever() {
        let text = |f: &dyn Fn(usize) -> String| (0..40_000).map(f).collect::<String>();
        let base = text(&|i| format!("line {i}\n"));
        let ours = text(&|i| format!("ours {}\n", i * 7));
        let theirs = base.replacen("line 5\n", "five\n", 1);
        let start = std::time::Instant::now();
        assert_eq!(merge(&base, &ours, &theirs), None);
        assert!(start.elapsed().as_secs() < 20);
    }
}
