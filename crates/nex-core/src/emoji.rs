//! Emoji made of several characters: a letter with its variation selector
//! (❤️), a skin tone (👍🏽), a joined sequence (👩‍💻), a flag (🇸🇰) and a
//! keycap (1️⃣). They show as one picture, so the caret steps over them as
//! one and they take the columns of one.

const ZWJ: char = '\u{200D}';
const VS16: char = '\u{FE0F}';
const KEYCAP: char = '\u{20E3}';

/// A character that is or can be drawn as an emoji.
pub fn is_emoji(c: char) -> bool {
    matches!(
        c as u32,
        0xA9 | 0xAE | 0x203C | 0x2049 | 0x2122 | 0x2139 | 0x2194..=0x2199 | 0x21A9..=0x21AA
            | 0x231A..=0x231B | 0x2328 | 0x23CF | 0x23E9..=0x23FA | 0x24C2 | 0x25AA..=0x25AB
            | 0x25B6 | 0x25C0 | 0x25FB..=0x25FE | 0x2600..=0x27BF | 0x2934..=0x2935
            | 0x2B05..=0x2B07 | 0x2B1B..=0x2B1C | 0x2B50 | 0x2B55 | 0x3030 | 0x303D | 0x3297
            | 0x3299 | 0x1F000..=0x1F1E5 | 0x1F200..=0x1FAFF
    )
}

fn is_flag_letter(c: char) -> bool {
    matches!(c as u32, 0x1F1E6..=0x1F1FF)
}

fn is_skin_tone(c: char) -> bool {
    matches!(c as u32, 0x1F3FB..=0x1F3FF)
}

/// The letters of the flags of regions (England, Scotland, Wales).
fn is_tag(c: char) -> bool {
    matches!(c as u32, 0xE0020..=0xE007F)
}

/// Can `c` stand in an emoji of several characters, after its first one?
fn is_part(c: char) -> bool {
    matches!(c, ZWJ | VS16 | KEYCAP) || is_flag_letter(c) || is_tag(c) || is_emoji(c)
}

/// Does `c` never belong to the characters before it? A text can be read from
/// it on without knowing them.
pub fn starts_anew(c: char) -> bool {
    c.is_ascii() || !is_part(c)
}

fn is_keycap_base(c: char) -> bool {
    matches!(c, '0'..='9' | '#' | '*')
}

/// What the characters read so far leave open.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Open {
    #[default]
    Nothing,
    /// An emoji, which a selector, a skin tone, a joiner or tags can follow.
    Emoji,
    /// An emoji and a joiner: another emoji goes on with it.
    Joined,
    /// The first letter of a flag.
    Flag,
    /// A digit, `#` or `*`; with its variation selector.
    Key,
    KeySelected,
}

/// Goes through a text and tells which characters belong to the emoji of
/// the character before them.
#[derive(Clone, Copy, Debug, Default)]
pub struct Clusters(Open);

impl Clusters {
    /// Takes the next character: true when it is part of the emoji before.
    pub fn joins(&mut self, c: char) -> bool {
        use Open::*;
        if c.is_ascii() {
            self.0 = if is_keycap_base(c) { Key } else { Nothing };
            return false;
        }
        let (joins, next) = match (self.0, c) {
            (Emoji, ZWJ) => (true, Joined),
            (Emoji, VS16) => (true, Emoji),
            (Emoji, _) if is_skin_tone(c) || is_tag(c) => (true, Emoji),
            (Joined, _) if is_emoji(c) => (true, Emoji),
            (Flag, _) if is_flag_letter(c) => (true, Nothing),
            (Key, VS16) => (true, KeySelected),
            (KeySelected, KEYCAP) => (true, Nothing),
            _ if is_flag_letter(c) => (false, Flag),
            _ if is_emoji(c) => (false, Emoji),
            _ => (false, Nothing),
        };
        self.0 = next;
        joins
    }

    /// Forgets what came before: the next character starts anew.
    pub fn reset(&mut self) {
        self.0 = Open::Nothing;
    }

    /// Does `next` make the character just taken an emoji two columns
    /// wide: a selector after a narrow symbol or a digit, or the second
    /// letter of a flag?
    pub fn widened_by(&self, next: char) -> bool {
        match self.0 {
            Open::Emoji | Open::Key => next == VS16,
            Open::Flag => is_flag_letter(next),
            _ => false,
        }
    }
}

/// The longest emoji looked back over, in characters.
const LONGEST: usize = 32;

/// The end of the emoji that starts at `pos`, or `pos + 1`. `at` gives the
/// character at a position, `None` past the end.
pub fn next(pos: usize, at: impl Fn(usize) -> Option<char>) -> usize {
    // the common case first: nothing that could belong to an emoji follows
    if !at(pos + 1).is_some_and(is_part) {
        return pos + 1;
    }
    let mut w = Clusters::default();
    if let Some(c) = at(pos) {
        w.joins(c);
    }
    let mut end = pos + 1;
    while at(end).is_some_and(|c| w.joins(c)) {
        end += 1;
    }
    end
}

/// The start of the emoji that ends at `pos` (above 0), or `pos - 1`.
pub fn prev(pos: usize, at: impl Fn(usize) -> Option<char>) -> usize {
    let mut from = pos - 1;
    while from > 0 && pos - from < LONGEST && at(from).is_some_and(is_part) {
        from -= 1;
    }
    loop {
        let end = next(from, &at);
        if end >= pos {
            return from;
        }
        from = end;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The pieces the caret steps over, and back the same way.
    fn steps(s: &str) -> Vec<String> {
        let chars: Vec<char> = s.chars().collect();
        let at = |i: usize| chars.get(i).copied();
        let mut stops = vec![0];
        while *stops.last().unwrap() < chars.len() {
            stops.push(next(*stops.last().unwrap(), at));
        }
        let mut back = vec![chars.len()];
        while *back.last().unwrap() > 0 {
            back.push(prev(*back.last().unwrap(), at));
        }
        back.reverse();
        assert_eq!(stops, back, "{s}");
        stops
            .windows(2)
            .map(|w| chars[w[0]..w[1]].iter().collect())
            .collect()
    }

    #[test]
    fn emoji_are_one_step() {
        for e in [
            "😀",
            "❤\u{FE0F}",
            "👍🏽",
            "👩\u{200D}💻",
            "👨\u{200D}👩\u{200D}👧\u{200D}👦",
            "🤷🏽\u{200D}♂\u{FE0F}",
            "🇸🇰",
            "1\u{FE0F}\u{20E3}",
            "🏴\u{E0067}\u{E0062}\u{E0065}\u{E006E}\u{E0067}\u{E007F}",
        ] {
            assert_eq!(steps(e), [e]);
            assert_eq!(steps(&format!("a{e}{e}1")), ["a", e, e, "1"]);
        }
        assert_eq!(steps("🇸🇰🇨🇿"), ["🇸🇰", "🇨🇿"]);
        assert_eq!(steps("🇸🇰🇨"), ["🇸🇰", "🇨"]);
    }

    #[test]
    fn other_text_is_a_character_at_a_time() {
        assert_eq!(steps("a1#é"), ["a", "1", "#", "é"]);
        // a joiner between letters steers the shaping of a script
        assert_eq!(steps("क\u{200D}ष"), ["क", "\u{200D}", "ष"]);
        assert_eq!(steps("e\u{301}"), ["e", "\u{301}"]);
        assert_eq!(steps("😀😀"), ["😀", "😀"]);
    }
}
