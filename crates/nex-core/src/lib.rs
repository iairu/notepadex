//! Document model of NotepadEX: the part of Notepad++ that Scintilla's
//! document and Notepad++'s `Buffer` class cover, written in Rust and free
//! of any user-interface dependency.

mod document;
mod encoding;
pub mod lang;
mod search;

pub use document::{Document, Edit, Selection};
pub use encoding::{decode, detect_eol, encode, Encoding, Eol};
pub use lang::{LangType, Language};
pub use search::{find, SearchOptions};
