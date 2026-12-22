//! What NotepadEX and its own plugins say to each other.
//!
//! A NotepadEX plugin is one WebAssembly module (`wasm32-unknown-unknown`)
//! with its `plugin.toml` in a custom section named [`SECTION`]. It runs in
//! a sandbox: it can import one function, `nex.call`, and everything it
//! does goes through that as a [`Call`] in JSON, checked against the
//! permissions the user gave it. NotepadEX in turn hands it [`Event`]s.
//!
//! The binary interface, version [`API_VERSION`]:
//!
//! * the module exports `memory`, `nex_alloc(len) -> ptr`,
//!   `nex_free(ptr, len)` and `nex_event(ptr, len)`;
//! * NotepadEX writes an [`Event`] as JSON into memory it got from
//!   `nex_alloc` and calls `nex_event`; the plugin frees it;
//! * the plugin calls `nex.call(ptr, len) -> i64` with a [`Call`] as JSON
//!   and gets the [`Reply`] as JSON, in memory NotepadEX got from
//!   `nex_alloc`: the pointer in the high 32 bits, the length in the low.
//!
//! Positions in documents are byte offsets into the UTF-8 text, as in a
//! Rust `str`.

use serde::{Deserialize, Serialize};
use serde_json::Value;

#[cfg(feature = "manifest")]
pub mod manifest;
pub mod ui;

/// The version of the interface: `api` in `plugin.toml`.
pub const API_VERSION: u32 = 1;
/// The custom section of the module that holds `plugin.toml`.
pub const SECTION: &str = "nex:plugin";

/// A document, as [`Call::Documents`] and the document events give it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DocumentInfo {
    /// Stays the same while the document is open.
    pub id: u64,
    /// The file name, or "new 1".
    pub name: String,
    /// `None` until it is saved.
    #[serde(default)]
    pub path: Option<String>,
    /// NotepadEX's name of its language: "rust", "markdown", "normal"...
    pub language: String,
    /// Goes up with every change.
    pub revision: u64,
    pub dirty: bool,
    pub read_only: bool,
    /// The length of the text in bytes.
    pub len: usize,
    pub lines: usize,
    /// The document that has the keyboard.
    pub active: bool,
}

/// Bytes `start..end` of a document. In a selection the caret is at
/// `caret`, one of the two.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Selection {
    pub anchor: usize,
    pub caret: usize,
}

impl Selection {
    pub fn start(&self) -> usize {
        self.anchor.min(self.caret)
    }
    pub fn end(&self) -> usize {
        self.anchor.max(self.caret)
    }
    pub fn is_empty(&self) -> bool {
        self.anchor == self.caret
    }
}

/// Puts `text` in place of bytes `start..end`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TextEdit {
    pub start: usize,
    pub end: usize,
    pub text: String,
}

/// How a range of text is marked.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Style {
    #[default]
    Underline,
    Squiggle,
    Dashes,
    Strike,
    Box,
    /// The background behind the text.
    Fill,
}

/// A symbol in the bookmark margin.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Symbol {
    Circle,
    Square,
    Arrow,
    Bar,
}

/// Something drawn on a document without changing it. It moves with the
/// text around it. Colours are `accent`, `error`, `warning`, `info`,
/// `success` and `muted`, which follow the theme, or `#rrggbb[aa]`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum Decoration {
    Range {
        start: usize,
        end: usize,
        #[serde(default)]
        style: Style,
        color: String,
        /// Shown while the pointer is on it.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        hover: Option<String>,
    },
    Line {
        /// Counted from 0.
        line: usize,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        background: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        symbol: Option<Symbol>,
        /// Of the symbol and the note.
        color: String,
        /// Text after the end of the line.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        note: Option<String>,
    },
}

/// A text of a document and the revision it was read at.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Text {
    pub text: String,
    pub revision: u64,
}

/// A file or folder of the workspace.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileEntry {
    /// With the folder's name first and `/` between: "project/src/main.rs".
    pub path: String,
    pub folder: bool,
}

/// The time where the user is.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Time {
    /// Seconds since 1970-01-01, counted in local time.
    pub local_seconds: i64,
    /// "2026-12-24T18:30:00", local time.
    pub local: String,
}

/// What a plugin asks of NotepadEX. The permission each needs is in its
/// comment; calls without one always work.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "call", rename_all = "snake_case")]
pub enum Call {
    /// A line in the plugin's log (NPP Plug-Ins > NotepadEX Plugins).
    Log {
        text: String,
    },
    /// A short text in the status bar.
    Notify {
        text: String,
    },
    /// A message box. Only while the plugin answers a command or a panel.
    Message {
        title: String,
        text: String,
    },
    /// The open documents: a list of [`DocumentInfo`]. `documents:read`.
    Documents,
    /// The document with the keyboard: a [`DocumentInfo`]. `documents:read`.
    ActiveDocument,
    /// A [`Text`]: the whole document, or bytes of it. `documents:read`.
    Text {
        document: u64,
        #[serde(default)]
        start: Option<usize>,
        #[serde(default)]
        end: Option<usize>,
    },
    /// A list of [`Selection`], the main one first. `documents:read`.
    Selections {
        document: u64,
    },
    /// `documents:read`.
    Select {
        document: u64,
        selections: Vec<Selection>,
    },
    /// Shows the document with the caret at `position`. `documents:read`.
    Reveal {
        document: u64,
        position: usize,
    },
    /// Edits in one undo step; their ranges are all of the text before the
    /// first and must not overlap. With `revision`, fails when the document
    /// has changed since. Answers the new revision. `documents:write`.
    Edit {
        document: u64,
        #[serde(default)]
        revision: Option<u64>,
        edits: Vec<TextEdit>,
    },
    /// A new, unsaved document: its [`DocumentInfo`]. `documents:write`.
    NewDocument {
        text: String,
    },
    /// Replaces the plugin's decorations called `set` in the document; an
    /// empty list takes them away. `documents:read`.
    Decorate {
        document: u64,
        set: String,
        decorations: Vec<Decoration>,
    },
    /// What a panel of the manifest shows.
    SetPanel {
        panel: String,
        content: ui::Node,
    },
    /// Opens a panel of the manifest.
    ShowPanel {
        panel: String,
    },
    /// How a command of the manifest shows in the menus.
    SetCommand {
        command: String,
        #[serde(default)]
        enabled: Option<bool>,
        #[serde(default)]
        checked: Option<bool>,
    },
    /// The value of a setting of the manifest.
    Setting {
        key: String,
    },
    SetSetting {
        key: String,
        value: Value,
    },
    /// A value the plugin stored, or null.
    Stored {
        key: String,
    },
    /// Keeps a value between runs; null forgets it.
    Store {
        key: String,
        value: Value,
    },
    /// Every file and folder in folder `path` of the workspace, or the
    /// workspace's folders: a list of [`FileEntry`]. `workspace:read`.
    ListFiles {
        #[serde(default)]
        path: String,
    },
    /// The text of a file of the workspace. `workspace:read`.
    ReadFile {
        path: String,
    },
    /// `workspace:write`.
    WriteFile {
        path: String,
        text: String,
    },
    /// Opens a file of the workspace in a tab. `workspace:read`.
    OpenFile {
        path: String,
    },
    /// Puts text on the clipboard. `clipboard:write`.
    Copy {
        text: String,
    },
    /// Sends a request and answers its number at once; the response comes
    /// as [`Event::HttpResponse`]. `network:<host>`.
    Http {
        #[serde(default = "get")]
        method: String,
        url: String,
        #[serde(default)]
        headers: Vec<(String, String)>,
        #[serde(default)]
        body: String,
    },
    /// A [`Time`].
    Time,
    /// [`Event::Timer`] with `id` in `millis` milliseconds; again with the
    /// same `id`, it starts over.
    Timer {
        id: String,
        millis: u32,
    },
}

fn get() -> String {
    "GET".into()
}

/// The answer to a [`Call`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Reply {
    Ok(Value),
    Error(String),
}

/// What NotepadEX tells a plugin.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "event", rename_all = "snake_case")]
#[non_exhaustive]
pub enum Event {
    /// The first one: the plugin was just loaded.
    Start {
        api: u32,
        /// NotepadEX's version.
        version: String,
        /// "windows", "macos", "linux" or "web".
        platform: String,
    },
    /// A command of the manifest was chosen.
    Command {
        id: String,
    },
    /// A panel came into view.
    PanelOpened {
        panel: String,
    },
    /// A control of a panel was used: `value` is null for buttons and
    /// links, true or false for checkboxes, else the text.
    PanelAction {
        panel: String,
        id: String,
        #[serde(default)]
        value: Value,
    },
    /// The user changed a setting.
    SettingChanged {
        key: String,
        value: Value,
    },
    Timer {
        id: String,
    },
    HttpResponse {
        request: u64,
        /// 0 when there is no answer; `error` says why.
        status: u16,
        #[serde(default)]
        headers: Vec<(String, String)>,
        #[serde(default)]
        body: String,
        #[serde(default)]
        error: Option<String>,
    },
    /// The document events come to the plugins that list them under
    /// `events` in the manifest and may read documents.
    DocumentOpened {
        document: DocumentInfo,
    },
    DocumentActivated {
        document: DocumentInfo,
    },
    /// Its text changed; several changes in a row come as one.
    DocumentChanged {
        document: DocumentInfo,
    },
    DocumentSaved {
        document: DocumentInfo,
    },
    SelectionChanged {
        document: DocumentInfo,
    },
    DocumentClosed {
        document: u64,
    },
}

/// The document events a manifest can ask for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum EventKind {
    DocumentOpened,
    DocumentActivated,
    DocumentChanged,
    DocumentSaved,
    SelectionChanged,
    DocumentClosed,
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// The JSON is the interface for plugins in other languages: it must
    /// not change within an API version.
    #[test]
    fn the_wire_format() {
        let call = |v: Value| serde_json::from_value::<Call>(v).unwrap();
        assert_eq!(call(json!({"call": "documents"})), Call::Documents);
        assert_eq!(
            call(json!({"call": "text", "document": 3})),
            Call::Text {
                document: 3,
                start: None,
                end: None
            }
        );
        assert_eq!(
            call(json!({"call": "http", "url": "https://a.test/"})),
            Call::Http {
                method: "GET".into(),
                url: "https://a.test/".into(),
                headers: vec![],
                body: String::new()
            }
        );
        let d: Decoration = serde_json::from_value(
            json!({"kind": "range", "start": 1, "end": 4, "style": "fill", "color": "accent"}),
        )
        .unwrap();
        assert!(matches!(
            d,
            Decoration::Range {
                style: Style::Fill,
                ..
            }
        ));
        assert_eq!(
            serde_json::to_value(Event::Command { id: "go".into() }).unwrap(),
            json!({"event": "command", "id": "go"})
        );
        assert_eq!(
            serde_json::to_value(Reply::Ok(json!(1))).unwrap(),
            json!({"ok": 1})
        );
        assert_eq!(
            serde_json::to_value(Reply::Error("no".into())).unwrap(),
            json!({"error": "no"})
        );
    }
}
