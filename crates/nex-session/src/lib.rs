//! NotepadEX sessions.
//!
//! A *session* is the set of documents open in one window: their files,
//! the text of the ones with unsaved changes, the caret and the active tab.
//! It plays the part of Notepad++'s `session.xml` together with its backup
//! snapshots, extended to several windows: every window has a session of its
//! own, with an id that Dropbox sync uses for the same session in the cloud.
//!
//! * [`Session`] is the stored form and its JSON.
//! * [`store`] keeps sessions on disk (desktop) and knows which ones a
//!   running window holds.
//! * [`instance`] hands the files of a second launch over to the running
//!   NotepadEX, so that they join its session instead of a new window.
//!
//! The JSON of a session:
//!
//! ```json
//! { "version": 2, "id": "0123456789abcdef", "updated_ms": 1765230000000,
//!   "open": true, "active": 0, "tabs": [
//!   { "name": "C:\\notes.txt", "untitled": "", "text": null, "encoding": "utf8",
//!     "eol": "crlf", "dirty": false, "caret": 12, "sync": "0123456789abcdef" } ] }
//! ```
//!
//! `name` is null for a document that was never saved; `untitled` is then
//! its "new 1" tab name. `text` is null when the document is its file on
//! disk unchanged: it is read again from the file. `sync` is the document's
//! id in Dropbox sync. `open` tells that the window of the session was open
//! when NotepadEX last quit, so it comes back at the next launch. Version 1
//! (the first web app) had no `id`, `updated_ms` or `open`.

use serde_json::{json, Value};

#[cfg(not(target_arch = "wasm32"))]
pub mod instance;
#[cfg(not(target_arch = "wasm32"))]
pub mod store;

pub const VERSION: u64 = 2;

/// One document of a session.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TabState {
    /// The file; none for a document never saved.
    pub name: Option<String>,
    /// "new 1" and so on, for a document without a file.
    pub untitled: String,
    /// The content, when the file alone does not give it back.
    pub text: Option<String>,
    pub encoding: String,
    pub eol: String,
    pub dirty: bool,
    pub caret: usize,
    /// Document id in Dropbox sync.
    pub sync: Option<String>,
}

/// The documents of one window.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Session {
    pub id: String,
    /// When the session last changed, in milliseconds since 1970.
    pub updated_ms: u64,
    /// The window was open when NotepadEX last quit.
    pub open: bool,
    pub active: usize,
    pub tabs: Vec<TabState>,
}

impl TabState {
    fn to_value(&self) -> Value {
        json!({
            "name": self.name,
            "untitled": self.untitled,
            "text": self.text,
            "encoding": self.encoding,
            "eol": self.eol,
            "dirty": self.dirty,
            "caret": self.caret,
            "sync": self.sync,
        })
    }

    fn from_value(v: &Value) -> TabState {
        let s = |k: &str| v[k].as_str().map(str::to_owned);
        TabState {
            name: s("name"),
            untitled: s("untitled").unwrap_or_default(),
            text: s("text"),
            encoding: s("encoding").unwrap_or_default(),
            eol: s("eol").unwrap_or_default(),
            dirty: v["dirty"].as_bool().unwrap_or(false),
            caret: v["caret"].as_u64().unwrap_or(0) as usize,
            sync: s("sync"),
        }
    }

    /// True when the tab holds nothing worth keeping: an untouched "new 1".
    pub fn is_blank(&self) -> bool {
        self.name.is_none() && !self.dirty && self.text.as_deref().unwrap_or("").is_empty()
    }
}

impl Session {
    pub fn new(id: impl Into<String>) -> Session {
        Session {
            id: id.into(),
            open: true,
            ..Default::default()
        }
    }

    pub fn to_json(&self) -> String {
        let tabs: Vec<Value> = self.tabs.iter().map(TabState::to_value).collect();
        json!({
            "version": VERSION,
            "id": self.id,
            "updated_ms": self.updated_ms,
            "open": self.open,
            "active": self.active,
            "tabs": tabs,
        })
        .to_string()
    }

    /// Reads a session. `fallback_id` names a version 1 session, which has
    /// no id of its own. None when `text` is not a session.
    pub fn from_json(text: &str, fallback_id: &str) -> Option<Session> {
        let root: Value = serde_json::from_str(text).ok()?;
        let tabs = root["tabs"].as_array()?;
        Some(Session {
            id: root["id"]
                .as_str()
                .filter(|s| is_valid_id(s))
                .unwrap_or(fallback_id)
                .to_owned(),
            updated_ms: root["updated_ms"].as_u64().unwrap_or(0),
            open: root["open"].as_bool().unwrap_or(true),
            active: root["active"].as_u64().unwrap_or(0) as usize,
            tabs: tabs.iter().map(TabState::from_value).collect(),
        })
    }

    /// True when the session holds no document worth bringing back.
    pub fn is_empty(&self) -> bool {
        self.tabs.iter().all(TabState::is_blank)
    }

    /// Adds files at the end, as opening them in the session's window
    /// would: a file already in the session is not added twice and becomes
    /// the active tab, and an untouched "new 1" alone gives way to the
    /// first file.
    pub fn append_files<S: AsRef<str>>(&mut self, files: &[S]) {
        for file in files {
            let file = file.as_ref();
            if let Some(i) = self
                .tabs
                .iter()
                .position(|t| t.name.as_deref() == Some(file))
            {
                self.active = i;
                continue;
            }
            if self.tabs.len() == 1 && self.tabs[0].is_blank() {
                self.tabs.clear();
            }
            self.tabs.push(TabState {
                name: Some(file.to_owned()),
                ..Default::default()
            });
            self.active = self.tabs.len() - 1;
        }
    }
}

/// Session ids are 16 lower case hex digits; anything else is refused so
/// that an id can name a file.
pub fn is_valid_id(id: &str) -> bool {
    id.len() == 16
        && id
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// An id from 8 random bytes.
pub fn id_from_bytes(bytes: [u8; 8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// A new random session id.
#[cfg(not(target_arch = "wasm32"))]
pub fn new_id() -> String {
    let mut bytes = [0u8; 8];
    getrandom::fill(&mut bytes).expect("the operating system provides randomness");
    id_from_bytes(bytes)
}

/// Milliseconds since 1970.
#[cfg(not(target_arch = "wasm32"))]
pub fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tab(name: Option<&str>) -> TabState {
        TabState {
            name: name.map(str::to_owned),
            untitled: if name.is_none() {
                "new 1".into()
            } else {
                String::new()
            },
            ..Default::default()
        }
    }

    #[test]
    fn json_round_trip() {
        let s = Session {
            id: "0123456789abcdef".into(),
            updated_ms: 42,
            open: false,
            active: 1,
            tabs: vec![
                TabState {
                    text: Some("hello".into()),
                    dirty: true,
                    encoding: "utf8".into(),
                    eol: "lf".into(),
                    caret: 3,
                    sync: Some("aa".into()),
                    ..tab(None)
                },
                tab(Some("/tmp/a.txt")),
            ],
        };
        assert_eq!(
            Session::from_json(&s.to_json(), "ffffffffffffffff"),
            Some(s)
        );
    }

    #[test]
    fn reads_version_1() {
        let v1 = r#"{ "version": 1, "active": 0, "tabs": [
            { "name": "notes.txt", "untitled": "", "text": "x", "encoding": "utf8",
              "eol": "lf", "dirty": true, "caret": 1, "sync": null } ] }"#;
        let s = Session::from_json(v1, "0000000000000001").unwrap();
        assert_eq!(s.id, "0000000000000001");
        assert!(s.open);
        assert_eq!(s.tabs[0].text.as_deref(), Some("x"));
        assert!(Session::from_json("{}", "0000000000000001").is_none());
        assert!(Session::from_json("not json", "0000000000000001").is_none());
    }

    #[test]
    fn refuses_ids_that_are_not_file_safe() {
        let text = r#"{"id":"../../etc/passwd","tabs":[]}"#;
        assert_eq!(
            Session::from_json(text, "0000000000000002").unwrap().id,
            "0000000000000002"
        );
        assert!(is_valid_id("0123456789abcdef"));
        assert!(!is_valid_id("0123456789ABCDEF"));
        assert!(!is_valid_id("0123"));
    }

    #[test]
    fn append_replaces_blank_and_skips_duplicates() {
        let mut s = Session::new("0000000000000003");
        s.tabs.push(tab(None));
        s.append_files(&["/a", "/b"]);
        assert_eq!(s.tabs.len(), 2);
        assert_eq!(s.active, 1);
        s.append_files(&["/a"]);
        assert_eq!(s.tabs.len(), 2);
        assert_eq!(s.active, 0);

        // a "new 1" with text stays
        let mut s = Session::new("0000000000000004");
        s.tabs.push(TabState {
            text: Some("keep".into()),
            dirty: true,
            ..tab(None)
        });
        s.append_files(&["/a"]);
        assert_eq!(s.tabs.len(), 2);
    }

    #[test]
    fn ids() {
        assert_eq!(
            id_from_bytes([0, 1, 2, 3, 0xaa, 0xbb, 0xcc, 0xff]),
            "00010203aabbccff"
        );
        assert!(is_valid_id(&new_id()));
        assert_ne!(new_id(), new_id());
    }
}
