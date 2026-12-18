//! The words of a line worth checking. Like DSpellCheck, it leaves out
//! what is not prose: web addresses, e-mail addresses, paths, file names,
//! identifiers (`snake_case`, `camelCase`), words with digits and, by
//! default, words in capitals.

/// A word of a line: chars `start..end` of it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Word {
    pub start: usize,
    pub end: usize,
    pub text: String,
}

/// DSpellCheck's Settings > Advanced: which words are not checked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Options {
    /// Ignore words having numbers ("mp3", "4th").
    pub ignore_numbers: bool,
    /// Ignore words starting with a capital letter (names).
    pub ignore_capitalized: bool,
    /// Ignore words having capital letters not only at the start
    /// ("camelCase", "iPhone").
    pub ignore_mixed_case: bool,
    /// Ignore words in capitals ("NASA").
    pub ignore_all_caps: bool,
    /// Ignore words having `_` ("snake_case").
    pub ignore_underscore: bool,
    /// Words shorter than this are not checked.
    pub min_length: usize,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            ignore_numbers: true,
            ignore_capitalized: false,
            ignore_mixed_case: true,
            ignore_all_caps: true,
            ignore_underscore: true,
            min_length: 2,
        }
    }
}

fn is_apostrophe(c: char) -> bool {
    matches!(c, '\'' | '\u{2019}' | '\u{02BC}')
}

/// Letters, combining marks, digits and `_`: what a word is made of.
fn is_word_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_' || ('\u{0300}'..='\u{036F}').contains(&c) || is_mark(c)
}

/// Combining marks of the scripts whose vowel signs are not alphabetic.
fn is_mark(c: char) -> bool {
    matches!(c as u32, 0x0483..=0x0489 | 0x0591..=0x05C7 | 0x064B..=0x065F | 0x0900..=0x0903
        | 0x093A..=0x094F | 0x0951..=0x0957 | 0x0962..=0x0963 | 0x0981..=0x0983 | 0x09BC..=0x09D7
        | 0x0A01..=0x0A03 | 0x0A3C..=0x0A51 | 0x0B01..=0x0B03 | 0x0B3C..=0x0B57 | 0x0BBE..=0x0BD7
        | 0x0C00..=0x0C04 | 0x0C3E..=0x0C56 | 0x0D00..=0x0D03 | 0x0D3E..=0x0D57 | 0x200C..=0x200D)
}

/// Scripts written without spaces between words (Chinese, Japanese, Thai,
/// Lao, Khmer, Myanmar): a Hunspell dictionary cannot check them.
fn unspaced_script(c: char) -> bool {
    matches!(c as u32, 0x0E00..=0x0EFF | 0x1000..=0x109F | 0x1780..=0x17FF
        | 0x3040..=0x30FF | 0x3400..=0x4DBF | 0x4E00..=0x9FFF | 0xF900..=0xFAFF
        | 0xFF66..=0xFF9F | 0x20000..=0x3134F)
}

/// Whether a run between spaces is a web or e-mail address, or a path.
fn is_address(chunk: &str) -> bool {
    let lower = chunk.to_ascii_lowercase();
    lower.contains("://")
        || lower.starts_with("www.")
        || lower.starts_with("mailto:")
        || chunk.contains(":\\")
        || chunk.contains("\\\\")
        || chunk.trim_start_matches('\\').contains('\\') && !chunk.starts_with('\\')
        || chunk.starts_with('/')
        || chunk.starts_with("~/")
        || chunk
            .split_once('@')
            .is_some_and(|(a, b)| !a.is_empty() && b.contains('.'))
}

/// The words of `line` to check, by `opts`.
pub fn words(line: &str, opts: &Options) -> Vec<Word> {
    let chars: Vec<char> = line.chars().collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        // a run between spaces
        if chars[i].is_whitespace() {
            i += 1;
            continue;
        }
        let start = i;
        while i < chars.len() && !chars[i].is_whitespace() {
            i += 1;
        }
        let chunk: String = chars[start..i].iter().collect();
        if is_address(&chunk) {
            continue;
        }
        chunk_words(&chars, start, i, opts, &mut out);
    }
    out
}

fn chunk_words(chars: &[char], from: usize, to: usize, opts: &Options, out: &mut Vec<Word>) {
    let mut i = from;
    while i < to {
        if !is_word_char(chars[i]) {
            i += 1;
            continue;
        }
        let start = i;
        // a token: word chars, joined by an apostrophe or a dot between
        // two of them ("don't", "e.g", "main.rs")
        let mut dotted = false;
        while i < to {
            let c = chars[i];
            if is_word_char(c) {
                i += 1;
            } else if (is_apostrophe(c) || c == '.')
                && i + 1 < to
                && chars[i + 1].is_alphabetic()
                && i > start
            {
                dotted |= c == '.';
                i += 1;
            } else {
                break;
            }
        }
        let end = i;
        // file names, abbreviations and member access ("a.b") are not
        // words; nor is what a dot or `::` glues to ("x.y.z", "std::io")
        let sigil = |k: usize| {
            matches!(
                chars.get(k),
                Some('#' | '$' | '%' | '&' | '=' | '+' | '^' | '|' | '~' | '`')
            )
        };
        let path = |a: usize| chars.get(a) == Some(&':') && chars.get(a + 1) == Some(&':');
        // a TeX command or an escape (`\section`, `\n`)
        let glued_before = start > from
            && (sigil(start - 1) || chars[start - 1] == '\\' || (start >= 2 && path(start - 2)));
        if dotted || glued_before || sigil(end) || path(end) {
            continue;
        }
        let text: String = chars[start..end].iter().collect();
        if keep(&text, opts) {
            out.push(Word { start, end, text });
        }
    }
}

fn keep(word: &str, opts: &Options) -> bool {
    if word.chars().count() < opts.min_length.max(1) {
        return false;
    }
    if word.chars().any(unspaced_script) {
        return false;
    }
    if opts.ignore_numbers && word.chars().any(|c| c.is_numeric()) {
        return false;
    }
    if word.chars().all(|c| c.is_numeric() || c == '_') {
        return false;
    }
    if opts.ignore_underscore && word.contains('_') {
        return false;
    }
    let letters: Vec<char> = word.chars().filter(|c| c.is_alphabetic()).collect();
    let upper = letters.iter().filter(|c| c.is_uppercase()).count();
    let lower = letters.iter().filter(|c| c.is_lowercase()).count();
    if opts.ignore_all_caps && upper > 1 && lower == 0 {
        return false;
    }
    let first_upper = letters.first().is_some_and(|c| c.is_uppercase());
    if opts.ignore_capitalized && first_upper {
        return false;
    }
    let inner_upper = letters.iter().skip(1).any(|c| c.is_uppercase());
    if opts.ignore_mixed_case && inner_upper && lower > 0 {
        return false;
    }
    true
}
