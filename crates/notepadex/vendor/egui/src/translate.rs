//! NotepadEX: texts are shown in another language than they are written in.
//!
//! A program gives a function that translates. Every text of a widget goes
//! through it when it becomes a [`crate::WidgetText`] or [`crate::RichText`].
//! The text stays what it was for [`crate::WidgetText::text`] and for ids
//! made from it; only what is drawn, and told to screen readers, is the
//! translated one.

use alloc::sync::Arc;
use std::sync::RwLock;

/// Gives what to show for a text, or None to show it as it is.
///
/// It gets the very string the program passed, so it can tell a literal of
/// the program from a text made while running.
pub type Translator = fn(&str) -> Option<Arc<str>>;

static TRANSLATOR: RwLock<Option<Translator>> = RwLock::new(None);

/// Uses a translator from now on, or none.
pub fn set_translator(translator: Option<Translator>) {
    if let Ok(mut t) = TRANSLATOR.write() {
        *t = translator;
    }
}

/// What to show for a text, when that is another one.
#[inline]
pub fn translated(text: &str) -> Option<Arc<str>> {
    let translate = (*TRANSLATOR.read().ok()?)?;
    translate(text)
}
