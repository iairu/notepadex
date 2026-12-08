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
    c.is_alphanumeric() || c == '_'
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
            c == n || c.to_lowercase().eq(n.to_lowercase())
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
    let last = len - needle.len();
    let hit = |at: usize| matches_at(rope, at, &needle, opts).then_some((at, at + needle.len()));
    if opts.backward {
        let start = from.min(len).checked_sub(needle.len());
        if let Some(start) = start {
            if let Some(m) = (0..=start.min(last)).rev().find_map(hit) {
                return Some(m);
            }
        }
        if opts.wrap_around {
            let lo = start.map(|s| s + 1).unwrap_or(0);
            return (lo..=last).rev().find_map(hit);
        }
        None
    } else {
        if let Some(m) = (from.min(len)..=last).find_map(hit) {
            return Some(m);
        }
        if opts.wrap_around {
            return (0..from.min(last + 1)).find_map(hit);
        }
        None
    }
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
}
