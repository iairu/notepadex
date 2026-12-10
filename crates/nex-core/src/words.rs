//! What counts as a word character (Scintilla's `SCI_SETWORDCHARS`):
//! letters, digits and `_`, plus the characters of Preferences >
//! Delimiter > "Add your character as part of word". The setting is one
//! for the whole program, as in Notepad++.

use std::sync::RwLock;

static EXTRA: RwLock<Vec<char>> = RwLock::new(Vec::new());

/// Makes `chars` word characters as well (an empty string: the default
/// list). Whitespace is never one.
pub fn set_extra_word_chars(chars: &str) {
    let mut list: Vec<char> = chars.chars().filter(|c| !c.is_whitespace()).collect();
    list.sort_unstable();
    list.dedup();
    if let Ok(mut extra) = EXTRA.write() {
        *extra = list;
    }
}

/// The characters added to the default word characters.
pub fn extra_word_chars() -> String {
    EXTRA.read().map(|e| e.iter().collect()).unwrap_or_default()
}

/// Is `c` part of a word (double click, Ctrl+Left/Right, whole word
/// search, Smart Highlighting)?
pub fn is_word_char(c: char) -> bool {
    if c.is_alphanumeric() || c == '_' {
        return true;
    }
    if c.is_whitespace() {
        return false;
    }
    EXTRA.read().is_ok_and(|e| e.binary_search(&c).is_ok())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extra_chars() {
        // characters no other test uses: the setting is global
        assert!(is_word_char('a') && is_word_char('_') && !is_word_char('¤'));
        set_extra_word_chars("¤§ ");
        assert!(is_word_char('¤') && is_word_char('§') && !is_word_char(' '));
        assert_eq!(extra_word_chars(), "¤§");
        set_extra_word_chars("");
        assert!(!is_word_char('¤'));
    }
}
