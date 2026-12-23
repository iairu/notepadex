//! The keys that edit an input field: Select All, the clipboard, Undo and
//! Redo, the caret and deleting. Many are shortcuts of the menus too, which
//! are looked at first; while a field has the keyboard they are the field's
//! (the Search results' filter, the palette, the dialogs of the web app...).

use egui::{Key, KeyboardShortcut};

/// Whether an input field uses `s` itself.
pub fn edits(s: &KeyboardShortcut) -> bool {
    let m = s.modifiers;
    let ctrl = m.ctrl || m.command || m.mac_cmd;
    // macOS moves and deletes by words with Option
    if m.alt && !(cfg!(target_os = "macos") && !ctrl) {
        return false;
    }
    match s.logical_key {
        Key::A | Key::C | Key::X | Key::V | Key::Y => ctrl && !m.shift && !m.alt,
        Key::Z => ctrl && !m.alt,
        Key::ArrowLeft
        | Key::ArrowRight
        | Key::ArrowUp
        | Key::ArrowDown
        | Key::Home
        | Key::End
        | Key::Backspace
        | Key::Delete => true,
        Key::Insert => ctrl != m.shift,
        Key::Enter | Key::Tab => !ctrl && !m.alt,
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::Modifiers;

    #[test]
    fn a_field_keeps_its_own_keys_only() {
        let edits = |m, k| edits(&KeyboardShortcut::new(m, k));
        let (ctrl, shift) = (Modifiers::CTRL, Modifiers::SHIFT);
        for k in [Key::A, Key::C, Key::X, Key::V, Key::Z, Key::Y] {
            assert!(edits(ctrl, k), "{k:?}");
            assert!(edits(Modifiers::COMMAND, k), "{k:?}");
        }
        assert!(edits(ctrl | shift, Key::Z));
        assert!(edits(ctrl, Key::Backspace));
        assert!(edits(ctrl | shift, Key::ArrowLeft));
        assert!(edits(Modifiers::NONE, Key::Delete));
        assert!(edits(shift, Key::Insert));
        // the menus'
        for k in [Key::S, Key::F, Key::W, Key::Tab] {
            assert!(!edits(ctrl, k), "{k:?}");
        }
        assert!(!edits(ctrl | shift, Key::A));
        assert!(!edits(ctrl | Modifiers::ALT, Key::ArrowUp));
        assert!(!edits(Modifiers::NONE, Key::F3));
    }
}
