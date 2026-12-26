//! Right-to-left and complex scripts on the editor's grid of columns.
//!
//! The editor lays a line out in columns ([`crate::editor::col_of`]): the
//! caret, selections and clicks all go by them. A row holding Arabic or
//! Hebrew is shown in the order of the Unicode Bidirectional Algorithm
//! (UAX #9) instead: [`RowMap`] says on which column each character of the
//! row is drawn, where the caret between two characters stands, and which
//! character a click lands on. The columns a character takes do not
//! change, only their order.
//!
//! Under Edit > Text Direction RTL the editor draws everything mirrored
//! (the first column on the right): the paragraph is then right-to-left,
//! and the columns of [`RowMap`] count from the right, as the rest of the
//! editor's columns do there.
//!
//! Scripts whose letters join or combine (Arabic, Hebrew with its points,
//! the scripts of India and South-East Asia) are drawn a word at a time so
//! that the font shapes them: [`shaping_script`] tells which characters go
//! together.

use unicode_bidi::{bidi_class, BidiClass, BidiInfo, Level};

/// Longer lines are shown in logical order: ordering them on every frame
/// would cost more than it is worth (a minified file on one line).
const MAX_LINE: usize = 20_000;

/// A character of a row, where it is drawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Place {
    /// Its first column, in the order of the text.
    pub lcol: usize,
    /// The columns it takes.
    pub cols: usize,
    /// Its first column on screen.
    pub vcol: usize,
    /// It runs the way the columns count: a left-to-right character in a
    /// left-to-right paragraph, a right-to-left one under Text Direction
    /// RTL. The caret before it stands on its first column, else on the
    /// column after its last.
    pub fwd: bool,
    /// It is drawn right to left (an odd embedding level): a bracket
    /// is drawn mirrored.
    pub rtl: bool,
}

/// The characters of one row (char offsets `s0..s1` of a line) in the
/// order they are shown.
#[derive(Clone, Debug)]
pub struct RowMap {
    s0: usize,
    c0: usize,
    places: Vec<Place>,
}

/// Does `chars` hold anything that the Bidirectional Algorithm moves:
/// Hebrew, Arabic and the other right-to-left scripts, Arabic digits, or an
/// explicit right-to-left mark or embedding?
pub fn has_rtl(chars: &[char]) -> bool {
    chars.iter().any(|&c| is_rtl(c))
}

fn is_rtl(c: char) -> bool {
    use BidiClass::*;
    (c as u32) >= 0x0590 && matches!(bidi_class(c), R | AL | AN | RLE | RLO | RLI)
}

fn is_rtl_letter(c: char) -> bool {
    use BidiClass::*;
    (c as u32) >= 0x0590 && matches!(bidi_class(c), R | AL | AN)
}

static TRUE_ORDER: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// From now on, the characters that only order the text (`U+202E`...) have
/// no say on a line without right-to-left letters, and none turns letters
/// around: what a line shows is what it says (crate::deceptive).
pub fn show_true_order(on: bool) {
    TRUE_ORDER.store(on, std::sync::atomic::Ordering::Relaxed);
}

impl RowMap {
    /// The row `s0..s1` (char offsets) of the line `chars`, tabs every
    /// `tab` columns, the paragraph right to left with `base_rtl`. `None`
    /// when the row is shown in the order of the text: no right-to-left
    /// text in a left-to-right paragraph.
    pub fn new(chars: &[char], s0: usize, s1: usize, tab: usize, base_rtl: bool) -> Option<RowMap> {
        let honest = TRUE_ORDER.load(std::sync::atomic::Ordering::Relaxed);
        Self::ordered(chars, s0, s1, tab, base_rtl, honest)
    }

    /// `honest`: see [`show_true_order`].
    fn ordered(
        chars: &[char],
        s0: usize,
        s1: usize,
        tab: usize,
        base_rtl: bool,
        honest: bool,
    ) -> Option<RowMap> {
        let s1 = s1.min(chars.len());
        let s0 = s0.min(s1);
        if chars.len() > MAX_LINE || (!base_rtl && !has_rtl(chars)) {
            return None;
        }
        let letters = !honest || chars.iter().any(|&c| is_rtl_letter(c));
        if !base_rtl && !letters {
            return None;
        }
        // an override, or any such character where there is nothing to order
        let ignored = |c: char| {
            honest
                && (matches!(c, '\u{202D}' | '\u{202E}')
                    || !letters && nex_core::deceptive::is_order_control(c))
        };
        let base = if base_rtl { Level::rtl() } else { Level::ltr() };
        let mut levels = vec![base; s1 - s0];
        if s1 > s0 {
            // (a character without a direction, as long as those)
            let shown = |&c: &char| if ignored(c) { '\u{200B}' } else { c };
            let text: String = chars.iter().map(shown).collect();
            let starts: Vec<usize> = text
                .char_indices()
                .map(|(i, _)| i)
                .chain(std::iter::once(text.len()))
                .collect();
            let (b0, b1) = (starts[s0], starts[s1]);
            let info = BidiInfo::new(&text, Some(base));
            for para in &info.paragraphs {
                let r = para.range.start.max(b0)..para.range.end.min(b1);
                if r.is_empty() {
                    continue;
                }
                let lv = info.reordered_levels(para, r.clone());
                for (i, level) in levels.iter_mut().enumerate() {
                    let b = starts[s0 + i];
                    if r.contains(&b) {
                        *level = lv[b];
                    }
                }
            }
        }

        let mut places = Vec::with_capacity(s1 - s0);
        let mut col = 0;
        let cells = crate::editor::columns(chars.iter().copied(), 0, tab).take(s1);
        for (i, (_, at, next)) in cells.enumerate() {
            if i >= s0 {
                let rtl = levels[i - s0].is_rtl();
                places.push(Place {
                    lcol: at,
                    cols: next - at,
                    vcol: 0,
                    fwd: rtl == base_rtl,
                    rtl,
                });
            }
            col = next;
        }
        let c0 = places.first().map_or(col, |p| p.lcol);
        // left to right on screen; the columns count from the right under
        // Text Direction RTL
        let order = BidiInfo::reorder_visual(&levels);
        let mut v = c0;
        let mut put = |i: usize| {
            places[i].vcol = v;
            v += places[i].cols;
        };
        if base_rtl {
            order.iter().rev().for_each(|&i| put(i));
        } else {
            order.iter().for_each(|&i| put(i));
        }
        // a combining mark (no columns of its own) stays with the letter
        // it sits on, wherever the order put it
        for i in 1..places.len() {
            if places[i].cols == 0 {
                places[i].vcol = places[i - 1].vcol;
            }
        }
        Some(RowMap { s0, c0, places })
    }

    /// The row's first column (in the line's columns).
    pub fn c0(&self) -> usize {
        self.c0
    }

    /// Where the character at char offset `off` of the line is drawn.
    pub fn place(&self, off: usize) -> Option<&Place> {
        self.places.get(off.checked_sub(self.s0)?)
    }

    /// The column on screen of the character at char offset `off` of the
    /// line (its first column), or of the caret there past the row.
    pub fn vcol(&self, off: usize) -> usize {
        self.place(off)
            .map_or_else(|| self.caret_col(off), |p| p.vcol)
    }

    /// The column on screen of the caret before the character at char
    /// offset `off` of the line: by that character, or after the one
    /// before it at the end of the row (or before a combining mark, which
    /// takes no room).
    pub fn caret_col(&self, off: usize) -> usize {
        let n = self.places.len();
        let i = off.saturating_sub(self.s0).min(n);
        let before = |p: &Place| if p.fwd { p.vcol } else { p.vcol + p.cols };
        let after = |p: &Place| if p.fwd { p.vcol + p.cols } else { p.vcol };
        if let Some(p) = self.places.get(i).filter(|p| p.cols > 0) {
            return before(p);
        }
        if let Some(p) = self.places[..i].iter().rev().find(|p| p.cols > 0) {
            return after(p);
        }
        if let Some(p) = self.places[i..].iter().find(|p| p.cols > 0) {
            return before(p);
        }
        self.c0
    }

    /// The char offset (in the line) of the caret position nearest to the
    /// boundary before screen column `col`: before or after the character
    /// drawn there, as its direction has it.
    pub fn offset_at(&self, col: usize) -> usize {
        let wide = || self.places.iter().enumerate().filter(|(_, p)| p.cols > 0);
        // after a character: past the combining marks that go with it
        let after = |i: usize| {
            let marks = self.places[i + 1..]
                .iter()
                .take_while(|p| p.cols == 0)
                .count();
            self.s0 + i + 1 + marks
        };
        let edge = |i: usize, p: &Place, right: bool| {
            if right == p.fwd {
                after(i)
            } else {
                self.s0 + i
            }
        };
        if let Some((i, p)) = wide().find(|(_, p)| (p.vcol..p.vcol + p.cols).contains(&col)) {
            // past the middle of a wide character: after it
            return edge(i, p, (col - p.vcol) * 2 > p.cols);
        }
        if let Some((i, p)) = wide().max_by_key(|(_, p)| p.vcol) {
            if col >= p.vcol + p.cols {
                return edge(i, p, true);
            }
        }
        match wide().min_by_key(|(_, p)| p.vcol) {
            Some((i, p)) => edge(i, p, false),
            None => self.s0 + self.places.len(),
        }
    }

    /// The columns on screen of the characters at char offsets `a..b` of
    /// the line: one span for each run that is together on screen.
    pub fn spans(&self, a: usize, b: usize) -> Vec<(usize, usize)> {
        let lo = a.saturating_sub(self.s0).min(self.places.len());
        let hi = b.saturating_sub(self.s0).min(self.places.len());
        let mut cells: Vec<(usize, usize)> = self.places[lo..hi.max(lo)]
            .iter()
            .filter(|p| p.cols > 0)
            .map(|p| (p.vcol, p.vcol + p.cols))
            .collect();
        cells.sort_unstable();
        let mut out: Vec<(usize, usize)> = Vec::new();
        for (x0, x1) in cells {
            match out.last_mut() {
                Some(last) if x0 <= last.1 => last.1 = last.1.max(x1),
                _ => out.push((x0, x1)),
            }
        }
        out
    }
}

/// A bracket drawn in a right-to-left run: its mirror image (Bidi_Mirrored,
/// rule L4 of UAX #9), so "(" opens on the right.
pub fn mirrored(c: char) -> char {
    match c {
        '(' => ')',
        ')' => '(',
        '[' => ']',
        ']' => '[',
        '{' => '}',
        '}' => '{',
        '<' => '>',
        '>' => '<',
        '«' => '»',
        '»' => '«',
        '‹' => '›',
        '›' => '‹',
        '⁅' => '⁆',
        '⁆' => '⁅',
        '≤' => '≥',
        '≥' => '≤',
        '⟨' => '⟩',
        '⟩' => '⟨',
        '〈' => '〉',
        '〉' => '〈',
        '﴾' => '﴿',
        '﴿' => '﴾',
        _ => c,
    }
}

/// Characters whose glyphs a font must shape together, a word at a time:
/// the script they belong to (letters of the same script go together),
/// `Some(0)` for the joiners and marks that go with any script, `None`
/// for text drawn a character at a time. Arabic letters take another form
/// at the start, middle and end of a word and join; Hebrew points sit on
/// their letter; the scripts of India and South-East Asia build conjuncts
/// and move vowel signs around their consonant.
pub fn shaping_script(c: char) -> Option<u32> {
    let n = c as u32;
    match n {
        // zero width non-joiner and joiner: they steer the joining
        0x200C | 0x200D => Some(0),
        // Arabic-Indic and Eastern Arabic-Indic digits: numbers, which run
        // left to right inside right-to-left text
        0x0660..=0x0669 | 0x06F0..=0x06F9 => None,
        // Arabic, Syriac, Arabic Supplement, Thaana, NKo, Samaritan,
        // Mandaic, Syriac Supplement, Arabic Extended
        0x0600..=0x08FF => Some(0x0600),
        // Arabic Presentation Forms-A and B
        0xFB50..=0xFDFF | 0xFE70..=0xFEFF => Some(0x0600),
        // Hebrew, its presentation forms
        0x0590..=0x05FF | 0xFB1D..=0xFB4F => Some(0x0590),
        // Devanagari to Sinhala, Thai, Lao, Tibetan, Myanmar: one script
        // a block of 128
        0x0900..=0x0FFF => Some(n & !0x7F),
        0x1000..=0x109F => Some(0x1000),
        // Khmer, Khmer symbols
        0x1780..=0x17FF | 0x19E0..=0x19FF => Some(0x1780),
        // Devanagari Extended, Vedic extensions
        0xA8E0..=0xA8FF | 0x1CD0..=0x1CFF => Some(0x0900),
        // Myanmar Extended-A and B
        0xA9E0..=0xA9FF | 0xAA60..=0xAA7F => Some(0x1000),
        _ if is_mark(c) => Some(0),
        _ => None,
    }
}

/// The spacing vowel signs and other spacing marks (General Category Mc)
/// of the Indic, Myanmar and Khmer scripts: they combine with their
/// consonant but take room beside it, so they keep a column of their own
/// (some of them count as zero width in East Asian terms).
pub fn is_spacing_mark(c: char) -> bool {
    matches!(
        c as u32,
        0x0903 | 0x093B | 0x093E..=0x0940 | 0x0949..=0x094C | 0x094E..=0x094F |
        0x0982..=0x0983 | 0x09BE..=0x09C0 | 0x09C7..=0x09C8 | 0x09CB..=0x09CC | 0x09D7 |
        0x0A03 | 0x0A3E..=0x0A40 | 0x0A83 | 0x0ABE..=0x0AC0 | 0x0AC9 | 0x0ACB..=0x0ACC |
        0x0B02..=0x0B03 | 0x0B3E | 0x0B40 | 0x0B47..=0x0B48 | 0x0B4B..=0x0B4C | 0x0B57 |
        0x0BBE..=0x0BBF | 0x0BC1..=0x0BC2 | 0x0BC6..=0x0BC8 | 0x0BCA..=0x0BCC | 0x0BD7 |
        0x0C01..=0x0C03 | 0x0C41..=0x0C44 | 0x0C82..=0x0C83 | 0x0CBE | 0x0CC0..=0x0CC4 |
        0x0CC7..=0x0CC8 | 0x0CCA..=0x0CCB | 0x0CD5..=0x0CD6 | 0x0CF3 | 0x0D02..=0x0D03 |
        0x0D3E..=0x0D40 | 0x0D46..=0x0D48 | 0x0D4A..=0x0D4C | 0x0D57 | 0x0D82..=0x0D83 |
        0x0DCF..=0x0DD1 | 0x0DD8..=0x0DDF | 0x0DF2..=0x0DF3 | 0x102B..=0x102C | 0x1031 |
        0x1038 | 0x103B..=0x103C | 0x1056..=0x1057 | 0x1062..=0x1064 | 0x1067..=0x106D |
        0x1083..=0x1084 | 0x1087..=0x108C | 0x108F | 0x109A..=0x109C | 0x17B6 |
        0x17BE..=0x17C5 | 0x17C7..=0x17C8
    )
}

/// Letters of the scripts whose glyphs are about as wide as two columns
/// of a monospaced font (Tamil, Telugu, Kannada, Malayalam, Sinhala,
/// Myanmar, Khmer): they take two columns, as the wide characters of East
/// Asian scripts do, instead of being drawn too small to read.
pub fn is_wide_script(c: char) -> bool {
    matches!(c as u32, 0x0B80..=0x0DFF | 0x1000..=0x109F | 0x1780..=0x17FF) && !is_mark(c)
}

/// A combining mark that takes no columns of its own.
fn is_mark(c: char) -> bool {
    !c.is_ascii() && unicode_width::UnicodeWidthChar::width(c) == Some(0) && c != '\u{200B}'
}

#[cfg(test)]
mod tests {
    use super::*;

    fn map(s: &str, rtl: bool) -> RowMap {
        let chars: Vec<char> = s.chars().collect();
        RowMap::new(&chars, 0, chars.len(), 4, rtl).expect("ordered")
    }

    /// The row as shown, left to right on screen.
    fn shown(s: &str, rtl: bool) -> String {
        let chars: Vec<char> = s.chars().collect();
        let m = map(s, rtl);
        let total: usize = m.places.iter().map(|p| p.cols).sum();
        let mut cells: Vec<(usize, char)> = chars
            .iter()
            .zip(&m.places)
            .map(|(&c, p)| {
                let screen = if rtl { total - p.vcol - p.cols } else { p.vcol };
                (screen, if p.rtl { mirrored(c) } else { c })
            })
            .collect();
        cells.sort_by_key(|c| c.0);
        cells.into_iter().map(|c| c.1).collect()
    }

    #[test]
    fn latin_alone_keeps_its_order() {
        let chars: Vec<char> = "hello world".chars().collect();
        assert!(RowMap::new(&chars, 0, chars.len(), 4, false).is_none());
    }

    #[test]
    fn hebrew_in_latin_reads_right_to_left() {
        // "abc אבג def": the Hebrew word is reversed on screen
        assert_eq!(shown("abc אבג def", false), "abc גבא def");
    }

    #[test]
    fn latin_in_rtl_paragraph_reads_left_to_right() {
        // the old mirroring showed "olleh"; under Text Direction RTL the
        // Latin text still reads left to right, at the right of the row
        assert_eq!(shown("hello", true), "hello");
        assert_eq!(shown("שלום world", true), "world םולש");
    }

    #[test]
    fn numbers_run_left_to_right_in_hebrew() {
        assert_eq!(shown("אב 123 גד", false), "דג 123 בא");
    }

    #[test]
    fn brackets_mirror_in_rtl_runs() {
        assert_eq!(shown("א(ב)ג", false), "ג(ב)א");
    }

    #[test]
    fn caret_follows_the_direction_of_the_character() {
        let m = map("ab אב", false);
        // before 'a': column 0; before 'א' (offset 3, drawn at column 4):
        // on the right of it
        assert_eq!(m.caret_col(0), 0);
        assert_eq!(m.caret_col(3), 5);
        // before 'ב' (drawn at column 3): its right edge
        assert_eq!(m.caret_col(4), 4);
        // the end of the line: after 'ב', on its left
        assert_eq!(m.caret_col(5), 3);
    }

    #[test]
    fn clicks_land_on_the_caret_positions() {
        let m = map("ab אב", false);
        for off in 0..=5 {
            let col = m.caret_col(off);
            let back = m.offset_at(col);
            assert_eq!(m.caret_col(back), col, "offset {off}");
        }
        // past the end on screen: after the rightmost character, which is
        // 'א', so before it in the text
        assert_eq!(m.offset_at(9), 3);
    }

    #[test]
    fn selections_split_into_runs_on_screen() {
        // "ab" and "א" selected: columns 0..2 and 4..5 on screen
        let m = map("ab אב", false);
        assert_eq!(m.spans(0, 2), vec![(0, 2)]);
        assert_eq!(m.spans(1, 4), vec![(1, 3), (4, 5)]);
    }

    #[test]
    fn wrapped_rows_order_on_their_own() {
        let chars: Vec<char> = "אב גד".chars().collect();
        let m = RowMap::new(&chars, 3, 5, 4, false).unwrap();
        // the second row holds "גד" at columns 3 and 4, reversed
        assert_eq!(m.place(3).unwrap().vcol, 4);
        assert_eq!(m.place(4).unwrap().vcol, 3);
        assert_eq!(m.c0(), 3);
    }

    #[test]
    fn tabs_keep_their_columns() {
        let m = map("\tאב", false);
        assert_eq!(m.place(0).unwrap().cols, 4);
        assert_eq!(m.place(1).unwrap().vcol, 5);
        assert_eq!(m.place(2).unwrap().vcol, 4);
    }

    #[test]
    fn marks_stay_with_their_letter() {
        // Devanagari in a right-to-left paragraph: the viramas go where
        // the consonant before them is
        let m = map("क्षत्र", true);
        assert_eq!(m.place(1).unwrap().vcol, m.place(0).unwrap().vcol);
        assert_eq!(m.place(4).unwrap().vcol, m.place(3).unwrap().vcol);
        // Hebrew points
        let m = map("ab שָׁלוֹם", false);
        assert_eq!(m.place(4).unwrap().vcol, m.place(3).unwrap().vcol);
        assert_eq!(m.place(5).unwrap().vcol, m.place(3).unwrap().vcol);
    }

    #[test]
    fn words_of_a_script_shape_together() {
        assert_eq!(shaping_script('ب'), shaping_script('ﺏ'));
        assert_eq!(shaping_script('क'), Some(0x0900));
        assert_eq!(shaping_script('\u{094D}'), Some(0x0900)); // virama
        assert_ne!(shaping_script('क'), shaping_script('க'));
        assert_eq!(shaping_script('\u{200D}'), Some(0));
        assert_eq!(shaping_script('\u{0301}'), Some(0));
        assert_eq!(shaping_script('a'), None);
        assert_eq!(shaping_script('٣'), None);
    }

    #[test]
    fn wide_scripts_take_two_columns() {
        assert_eq!(crate::editor::char_cols('க'), 2);
        assert_eq!(crate::editor::char_cols('ക'), 2);
        // the virama and vowel signs that combine take none
        assert_eq!(crate::editor::char_cols('\u{0BCD}'), 0);
        assert_eq!(crate::editor::char_cols('क'), 1);
        assert_eq!(crate::editor::char_cols('ب'), 1);
        // Bengali aa and Tamil i: spacing vowel signs, a column each
        assert_eq!(crate::editor::char_cols('\u{09BE}'), 1);
        assert_eq!(crate::editor::char_cols('\u{0BBF}'), 1);
    }

    /// Preferences > Highlighting > Deceptive Characters.
    #[test]
    fn hidden_characters_do_not_turn_code_around() {
        let chars: Vec<char> = "a\u{202E}bc\u{2067}d".chars().collect();
        let n = chars.len();
        let new = |honest| RowMap::ordered(&chars, 0, n, 4, false, honest);
        assert!(new(false).is_some());
        assert!(new(true).is_none());
        // Hebrew still runs from right to left, and Latin letters never do
        let chars: Vec<char> = "אב\u{202E}xy".chars().collect();
        let map = RowMap::ordered(&chars, 0, 5, 4, false, true).unwrap();
        let cols: Vec<usize> = [0, 1, 3, 4].map(|i| map.vcol(i)).into();
        assert_eq!(cols, [1, 0, 2, 3]);
    }
}
