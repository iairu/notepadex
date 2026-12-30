//! Document model of NotepadEX: the part of Notepad++ that Scintilla's
//! document and Notepad++'s `Buffer` class cover, written in Rust and free
//! of any user-interface dependency.
//!
//! The text itself is held by the zedex editing core (the `text`, `rope`
//! and `sum_tree` crates of iairu/zedex, the Zed fork), re-exported here as
//! [`text`] for code that wants its anchors, versions or rope directly.

pub mod age;
mod asleep;
pub mod container;
pub mod deceptive;
mod document;
pub mod editorconfig;
pub mod emoji;
mod encoding;
pub mod fs;
pub mod huge;
pub mod jsonc;
pub mod lang;
pub mod leaks;
pub mod master;
mod oem;
pub mod panics;
pub mod safe_write;
pub mod seal;
mod search;
mod search_text;
pub mod secret;
pub mod snippet;
pub mod ssh;
pub mod ssh_key;
pub mod there;
pub mod window;
mod words;
pub mod wsl;

pub use asleep::{
    wipe_dropped_texts, Bed, Bedding, Packer, TextIsSealed, TextKeys, TextKeysAgain,
};
pub use clock;
pub use document::{
    set_undo_limit, undo_limit, Change, Document, Edit, Encryption, FileContent, FileFormat,
    FrozenBytes, FrozenText, HistoryPart, HistoryPlace, LineMark, Lost, PartKey, Places, SaveMark,
    Selection, StepKind, StoredHistory, TextState, DEFAULT_UNDO_LIMIT,
};
pub use encoding::{
    ansi_code_page, code_page_for_locale, decode, decode_as, decode_code_page, decode_vec,
    detect_charset, detect_eol, detects_encoding, encode, encode_code_page, is_binary,
    lost_characters, set_detect_encoding, set_system_locale, Encoding, Eol, CHARACTER_SETS,
};
pub use lang::{LangType, Language};
pub use search::{find, SearchOptions};
pub use search_text::{FoundMarks, SearchText};
pub use text;
pub use words::{extra_word_chars, is_word_char, set_extra_word_chars};
