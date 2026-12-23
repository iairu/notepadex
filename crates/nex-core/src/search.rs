//! Plain-text search (the "Normal" search mode of the Find dialog) over
//! the zedex rope, in char indices.

use text::Rope;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SearchOptions {
    pub match_case: bool,
    pub whole_word: bool,
    pub wrap_around: bool,
    pub backward: bool,
}

fn is_word(c: char) -> bool {
    crate::words::is_word_char(c)
}

fn char_at(rope: &Rope, pos: usize) -> char {
    rope.chars_at(rope.char_to_offset(pos))
        .next()
        .unwrap_or('\0')
}

fn matches_at(rope: &Rope, at: usize, needle: &[char], opts: &SearchOptions) -> bool {
    let len = rope.summary().chars;
    if at + needle.len() > len {
        return false;
    }
    let mut it = rope.chars_at(rope.char_to_offset(at));
    for &n in needle {
        let Some(c) = it.next() else { return false };
        let same = if opts.match_case {
            c == n
        } else {
            c == n || lower_eq(c, n)
        };
        if !same {
            return false;
        }
    }
    if opts.whole_word {
        if at > 0 && is_word(char_at(rope, at - 1)) {
            return false;
        }
        let end = at + needle.len();
        if end < len && is_word(char_at(rope, end)) {
            return false;
        }
    }
    true
}

/// Finds `needle` starting at char index `from` (searching towards the
/// start when `opts.backward`, in which case a match must end at or before
/// `from`). Returns the char range of the match.
pub fn find(
    rope: &Rope,
    needle: &str,
    from: usize,
    opts: &SearchOptions,
) -> Option<(usize, usize)> {
    let needle: Vec<char> = needle.chars().collect();
    let len = rope.summary().chars;
    if needle.is_empty() || needle.len() > len {
        return None;
    }
    // where a match may start: `first..end`, looked at in one go through
    // the text, and only compared in full where a char of it fits
    let same = |c: char, n: char| {
        c == n
            || !opts.match_case
                && if c.is_ascii() && n.is_ascii() {
                    c.eq_ignore_ascii_case(&n)
                } else {
                    lower_eq(c, n)
                }
    };
    let found = |at: usize| (at, at + needle.len());
    let forward = |first: usize, end: usize| {
        rope.chars_at(rope.char_to_offset(first.min(len)))
            .zip(first..end)
            .find(|&(c, at)| same(c, needle[0]) && matches_at(rope, at, &needle, opts))
            .map(|(_, at)| found(at))
    };
    let backward = |first: usize, end: usize| {
        let last = needle.len() - 1;
        rope.reversed_chars_at(rope.char_to_offset((end + last).min(len)))
            .zip((first..end).rev())
            .find(|&(c, at)| same(c, needle[last]) && matches_at(rope, at, &needle, opts))
            .map(|(_, at)| found(at))
    };
    let end = len - needle.len() + 1;
    let from = from.min(len);
    if opts.backward {
        // a match ends at or before `from`
        let before = (from + 1).saturating_sub(needle.len()).min(end);
        backward(0, before).or_else(|| opts.wrap_around.then(|| backward(before, end))?)
    } else {
        forward(from, end).or_else(|| opts.wrap_around.then(|| forward(0, from.min(end)))?)
    }
}

fn lower_eq(a: char, b: char) -> bool {
    a.to_lowercase().eq(b.to_lowercase())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn forward_backward_wrap() {
        let r = Rope::from("foo Foo foobar foo");
        let o = SearchOptions::default();
        assert_eq!(find(&r, "foo", 0, &o), Some((0, 3)));
        assert_eq!(find(&r, "foo", 1, &o), Some((4, 7)));
        let cs = SearchOptions {
            match_case: true,
            ..o
        };
        assert_eq!(find(&r, "foo", 1, &cs), Some((8, 11)));
        let ww = SearchOptions {
            match_case: true,
            whole_word: true,
            ..o
        };
        assert_eq!(find(&r, "foo", 1, &ww), Some((15, 18)));
        assert_eq!(find(&r, "foo", 16, &ww), None);
        let wrap = SearchOptions {
            wrap_around: true,
            ..ww
        };
        assert_eq!(find(&r, "foo", 16, &wrap), Some((0, 3)));
        let back = SearchOptions {
            backward: true,
            ..o
        };
        assert_eq!(find(&r, "foo", 15, &back), Some((8, 11)));
        assert_eq!(find(&r, "foo", 2, &back), None);
        let back_wrap = SearchOptions {
            backward: true,
            wrap_around: true,
            ..o
        };
        assert_eq!(find(&r, "foo", 2, &back_wrap), Some((15, 18)));
        assert_eq!(find(&r, "", 0, &o), None);
    }

    /// As looking at every place one by one, on texts of all kinds.
    #[test]
    fn as_place_by_place() {
        let texts = ["aAaaBab aab", "", "a", "éÉ ß\u{212A}k K\n", "ab ab\r\nab"];
        let needles = ["a", "aa", "ab", "É", "k", "b a", "\r\n", "aab"];
        for text in texts {
            let r = Rope::from(text);
            let len = text.chars().count();
            for needle in needles {
                let n: Vec<char> = needle.chars().collect();
                for bits in 0..16 {
                    let o = SearchOptions {
                        match_case: bits & 1 != 0,
                        whole_word: bits & 2 != 0,
                        wrap_around: bits & 4 != 0,
                        backward: bits & 8 != 0,
                    };
                    let all: Vec<usize> =
                        (0..len).filter(|&at| matches_at(&r, at, &n, &o)).collect();
                    for from in 0..=len + 1 {
                        let want = if o.backward {
                            all.iter()
                                .rfind(|&&a| a + n.len() <= from)
                                .or_else(|| all.last().filter(|_| o.wrap_around))
                        } else {
                            all.iter()
                                .find(|&&a| a >= from)
                                .or_else(|| all.first().filter(|_| o.wrap_around))
                        };
                        let want = want.map(|&a| (a, a + n.len()));
                        assert_eq!(
                            find(&r, needle, from, &o),
                            want,
                            "{text:?} {needle:?} {from} {o:?}"
                        );
                    }
                }
            }
        }
    }
}
