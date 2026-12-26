//! Upper and lower case as one.

/// One character for all those that match each other when a search ignores
/// the case. Characters that do not match may share one too: that costs a
/// file read in vain, never a match.
pub fn fold(c: char) -> char {
    if c.is_ascii() {
        return c.to_ascii_lowercase();
    }
    match c {
        // equal without case, though neither is the other's capital
        '\u{1FD3}' => return '\u{0390}',
        '\u{1FE3}' => return '\u{03B0}',
        '\u{FB05}' => return '\u{FB06}',
        _ => {}
    }
    let upper = single(c.to_uppercase()).unwrap_or(c);
    single(upper.to_lowercase()).unwrap_or(upper)
}

/// The character, unless there are several ("ß" is "SS" in capitals).
fn single(mut chars: impl Iterator<Item = char>) -> Option<char> {
    let first = chars.next()?;
    chars.next().is_none().then_some(first)
}

#[cfg(test)]
mod tests {
    use super::*;
    use regex_syntax::hir::{ClassUnicode, ClassUnicodeRange};

    /// Every character there is, against the tables the regular
    /// expressions use.
    #[test]
    fn characters_that_match_without_case_fold_alike() {
        let mut wrong = Vec::new();
        for c in '\0'..=char::MAX {
            if !c.is_alphabetic() && c.to_lowercase().eq([c]) && c.to_uppercase().eq([c]) {
                continue;
            }
            let mut class = ClassUnicode::new([ClassUnicodeRange::new(c, c)]);
            class.case_fold_simple();
            for other in class.iter().flat_map(|r| r.start()..=r.end()) {
                if fold(other) != fold(c) {
                    wrong.push((c, other));
                }
            }
        }
        assert!(wrong.is_empty(), "{wrong:?}");
    }

    #[test]
    fn folds() {
        for (a, b) in [
            ('A', 'a'),
            ('Ž', 'ž'),
            ('\u{212A}', 'k'),
            ('ſ', 'S'),
            ('Σ', 'ς'),
        ] {
            assert_eq!(fold(a), fold(b));
        }
        assert_ne!(fold('a'), fold('á'));
    }
}
