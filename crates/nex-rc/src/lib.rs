//! A small parser for Windows resource scripts (`.rc`).
//!
//! NotepadEX reproduces the Notepad++ user interface from the original
//! resource scripts: every menu entry and every dialog control is read from
//! the same `.rc` data Notepad++ compiles, so texts, identifiers and
//! dialog-unit coordinates match the original exactly.
//!
//! Only the subset needed for that is supported: `#define` headers,
//! `MENU` resources and `DIALOG`/`DIALOGEX` templates. Other resource types
//! (icons, bitmaps, version info...) are skipped.

mod defines;
mod lexer;
mod parser;

pub use defines::{Defines, Value};
pub use parser::{parse, Control, ControlKind, Dialog, Menu, MenuItem, ParseError, Resources};

/// Removes the `&` access-key markers from a menu or control caption.
/// `&&` is an escaped literal ampersand.
pub fn strip_mnemonic(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '&' {
            if chars.peek() == Some(&'&') {
                chars.next();
                out.push('&');
            }
        } else {
            out.push(c);
        }
    }
    out
}

/// Returns the access key (lower-cased) of a caption, if it has one.
pub fn mnemonic(text: &str) -> Option<char> {
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '&' {
            match chars.next() {
                Some('&') => continue,
                Some(k) => return k.to_lowercase().next(),
                None => return None,
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mnemonics() {
        assert_eq!(strip_mnemonic("&File"), "File");
        assert_eq!(strip_mnemonic("Cloud && Link"), "Cloud & Link");
        assert_eq!(mnemonic("Save &As..."), Some('a'));
        assert_eq!(mnemonic("Cloud && Link"), None);
    }
}
