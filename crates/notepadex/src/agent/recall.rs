//! The messages sent before, with the arrow keys, in the message field of
//! the panel and in the prompt of Inline Assist. Up on the first line shows
//! the one before; Down on the last line goes to its end, and from there to
//! the next one, up to what was being typed. What is changed in one of them
//! stays until something is sent.

use egui::text::{CCursor, CCursorRange};
use egui::text_edit::{TextEditOutput, TextEditState};
use egui::{Galley, Id, Key, Ui};
use std::sync::Arc;

/// The most messages to go back.
pub(super) const MAX: usize = 100;

#[derive(Default)]
pub(super) struct Recall {
    /// The messages, the oldest first, and last what was being typed;
    /// empty until the first of them is asked for.
    messages: Vec<String>,
    /// The one in the field.
    at: usize,
    /// The caret goes to the end of the first row, once the rows are known.
    first_row: bool,
    /// The field as it was last shown.
    field: Option<(Id, Arc<Galley>)>,
}

impl Recall {
    /// Goes to the message before or after the one in the field. False when
    /// there is none.
    fn step(&mut self, text: &mut String, back: bool, sent: impl FnOnce() -> Vec<String>) -> bool {
        if self.messages.is_empty() {
            if !back {
                return false;
            }
            let mut messages = sent();
            // (Inline Assist keeps the prompt it was asked)
            if messages.last() == Some(text) {
                messages.pop();
            }
            if messages.is_empty() {
                return false;
            }
            self.at = messages.len();
            messages.push(text.clone());
            self.messages = messages;
        }
        let to = if back {
            self.at.checked_sub(1)
        } else {
            Some(self.at + 1)
        };
        let Some(message) = to.and_then(|to| self.messages.get(to)).cloned() else {
            return false;
        };
        self.messages[self.at] = std::mem::replace(text, message);
        self.at = to.unwrap_or_default();
        true
    }

    /// Before the field is shown: takes the arrow keys that leave the
    /// message in it. `sent` are the messages so far, the oldest first.
    pub fn keys(&mut self, text: &mut String, ui: &Ui, sent: impl FnOnce() -> Vec<String>) {
        let Some((id, galley)) = &self.field else {
            return;
        };
        let id = *id;
        if !ui.memory(|m| m.has_focus(id)) || galley.text() != text {
            return;
        }
        let pressed = |key| ui.input(|i| i.modifiers.is_none() && i.key_pressed(key));
        let back = pressed(Key::ArrowUp);
        if !back && !pressed(Key::ArrowDown) {
            return;
        }
        let Some(mut state) = TextEditState::load(ui.ctx(), id) else {
            return;
        };
        let Some(caret) = state.cursor.char_range().filter(CCursorRange::is_empty) else {
            return;
        };
        let leaves = if back {
            galley.layout_from_cursor(caret.primary).row == 0
        } else {
            caret.primary.index == galley.end().index
        };
        if !leaves || !self.step(text, back, sent) {
            return;
        }
        let key = if back { Key::ArrowUp } else { Key::ArrowDown };
        ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, key));
        self.first_row = back;
        let end = CCursor::new(text.chars().count());
        state.cursor.set_char_range(Some(CCursorRange::one(end)));
        state.store(ui.ctx(), id);
    }

    /// After the field was shown.
    pub fn shown(&mut self, field: &TextEditOutput, ui: &Ui) {
        let id = field.response.id;
        if std::mem::take(&mut self.first_row) {
            let end = field.galley.cursor_end_of_row(&CCursor::new(0));
            let mut state = field.state.clone();
            state.cursor.set_char_range(Some(CCursorRange::one(end)));
            state.store(ui.ctx(), id);
            ui.ctx().request_repaint();
        }
        self.field = Some((id, field.galley.clone()));
    }

    /// The text is a message as it was sent, or what was being typed as it
    /// was left: nothing in it is to be completed.
    pub fn unchanged(&self, text: &str) -> bool {
        self.messages.get(self.at).is_some_and(|m| m == text)
    }

    /// Something was sent: Up begins with it.
    pub fn reset(&mut self) {
        self.messages.clear();
        self.first_row = false;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn back_and_forth() {
        let sent = || vec!["one".to_string(), "two".to_string()];
        let mut r = Recall::default();
        let mut text = "draft".to_string();
        assert!(!r.step(&mut text, false, sent));
        assert!(!r.step(&mut text, true, Vec::new));
        assert_eq!(text, "draft");
        assert!(r.step(&mut text, true, sent));
        assert_eq!(text, "two");
        assert!(r.unchanged(&text));
        text.push('!');
        assert!(!r.unchanged(&text));
        assert!(r.step(&mut text, true, sent));
        assert_eq!(text, "one");
        assert!(!r.step(&mut text, true, sent));
        assert_eq!(text, "one");
        // what was changed is still there
        assert!(r.step(&mut text, false, sent));
        assert_eq!(text, "two!");
        assert!(r.step(&mut text, false, sent));
        assert_eq!(text, "draft");
        assert!(!r.step(&mut text, false, sent));
        // a prompt that stayed in the field is not shown twice
        r.reset();
        text = "two".into();
        assert!(r.step(&mut text, true, sent));
        assert_eq!(text, "one");
    }
}
