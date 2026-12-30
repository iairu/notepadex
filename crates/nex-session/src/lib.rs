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
//!     "eol": "crlf", "dirty": false, "caret": 12, "sync": "0123456789abcdef",
//!     "anchor": 12, "first_line": 0, "lang": "cpp", "marks": [3], "folds": [10],
//!     "view": 0, "shown": true, "clone_of": null, "read_only": false,
//!     "pinned": false, "colour": null, "rtl": false } ] }
//! ```
//!
//! `name` is null for a document that was never saved; `untitled` is then
//! its "new 1" tab name. `text` is null when the document is its file on
//! disk unchanged: it is read again from the file. `sync` is the document's
//! id in Dropbox sync. `open` tells that the window of the session was open
//! when NotepadEX last quit, so it comes back at the next launch. Version 1
//! (the first web app) had no `id`, `updated_ms` or `open`.
//!
//! Version 3 keeps the rest of what Notepad++'s `session.xml` keeps:
//! `anchor` (the selection's other end), `first_line` (the first line
//! shown), `lang` (a language picked in the Language menu, by its
//! `langs.xml` name, or `udl:<name>` / `ext:<name>`), `marks` (bookmarked
//! lines), `folds` (folded fold headers), `view` (0 for the main view, 1 for
//! the second, and so on), `shown` (the tab its view shows), `clone_of`
//! (the index of the tab whose document this one shows in another view),
//! `read_only`, `pinned`, `colour` (0 to 4) and `rtl`. A version 2 session
//! reads with all of them at their defaults. `disk` is there for unsaved
//! text of a file: when the file was changed last and its size, so that a
//! change by another program is noticed after a restart too.
//!
//! Version 4 (desktop) keeps each text in a file of its own beside the JSON:
//! `text` is then null and `text_file` names it (see [`store`]). A session
//! with the texts in it reads as before. In version 5 those files can be
//! encrypted.
//!
//! `layout` tells how the views share the editor area ([`Layout`]); it is
//! there when there is more than one. A view is its number, a split an object:
//! `{ "stacked": false, "ratio": 0.5, "first": 0, "second": 1 }`. Without it
//! the views come back side by side. `shown_as` of a tab tells what it is
//! shown as in place of the plain text, or that it is shown as text
//! although it could be shown otherwise: `["log"]`, `["text:canvas"]` (the
//! names are the application's). Sessions of earlier versions have none.
//!
//! `protected` is there for a document with a password: its text is then an
//! ASCII-armored age file that this password opens, true when the document's
//! own file is written that way too.
//!
//! [`npp`] reads and writes the same session as Notepad++'s `session.xml`
//! (File > Load Session / Save Session).

use serde_json::{json, Value};

#[cfg(not(target_arch = "wasm32"))]
pub mod instance;
pub mod npp;
#[cfg(not(target_arch = "wasm32"))]
pub mod store;

pub const VERSION: u64 = 5;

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
    /// The other end of the selection; none when it is the caret.
    pub anchor: Option<usize>,
    /// The first line shown.
    pub first_line: usize,
    /// A language picked for the document (`langs.xml` name, `udl:<name>`
    /// or `ext:<name>`); none for the one its file name gives. In a
    /// `session.xml` ([`npp`]), the Language menu name, always given.
    pub lang: Option<String>,
    /// Bookmarked lines.
    pub marks: Vec<usize>,
    /// Folded fold headers.
    pub folds: Vec<usize>,
    /// The view it is in: 0 for the main view, 1 for the second, ...
    pub view: usize,
    /// The tab its view shows.
    pub shown: bool,
    /// Shows the document of tab `clone_of` (an index in the session) in
    /// another view: View > Clone to Other View.
    pub clone_of: Option<usize>,
    /// Edit > Read-Only.
    pub read_only: bool,
    pub pinned: bool,
    /// View > Tab > Apply Color 1 to 5 (0 to 4).
    pub colour: Option<u8>,
    /// Edit > Text Direction RTL.
    pub rtl: bool,
    /// The file as it was when `text` was last the same as it or was read
    /// from it: when it was changed (nanoseconds since 1970) and its size.
    /// Another one on the disk was changed by another program.
    pub disk: Option<(u64, u64)>,
    /// Notepad++'s backup of the unsaved text (`backupFilePath`), read
    /// from a `session.xml`; not part of the JSON.
    pub backup: Option<String>,
    /// Which part of its file `text` is, for a file with several (a sheet
    /// of an Excel workbook), in the words of the program.
    pub part: Option<String>,
    /// The file that [`store`] keeps `text` in. With no `text`, the text is
    /// in that file only: it was not read, or could not be.
    pub text_file: Option<String>,
    /// The files with the undo steps of the document, in the order
    /// `nex_core::StoredHistory` reads them ([`store::Store::write_history`]).
    pub history: Vec<String>,
    /// What it is shown as: a log, bytes in hex, a drawing as its text...
    /// None in a session that does not tell.
    pub shown_as: Option<Vec<String>>,
    /// The document has a password: `text` is no plain text but an
    /// ASCII-armored age file, which that password opens. True when its own
    /// file is written ASCII-armored too.
    pub protected: Option<bool>,
}

/// How the views share the editor area.
#[derive(Clone, Debug, PartialEq)]
pub enum Layout {
    /// One view, by its number ([`TabState::view`]).
    View(usize),
    /// Two parts side by side, or one above the other (`stacked`).
    Split {
        stacked: bool,
        /// The first part's share of the width (or height), 0 to 1.
        ratio: f32,
        first: Box<Layout>,
        second: Box<Layout>,
    },
}

impl Layout {
    /// The views, left to right and top to bottom.
    pub fn views(&self) -> Vec<usize> {
        match self {
            Layout::View(v) => vec![*v],
            Layout::Split { first, second, .. } => {
                let mut views = first.views();
                views.extend(second.views());
                views
            }
        }
    }

    fn to_value(&self) -> Value {
        match self {
            Layout::View(v) => json!(v),
            Layout::Split {
                stacked,
                ratio,
                first,
                second,
            } => json!({
                "stacked": stacked,
                "ratio": ratio,
                "first": first.to_value(),
                "second": second.to_value(),
            }),
        }
    }

    /// None when `v` is not a layout, or has a view twice.
    fn from_value(v: &Value) -> Option<Layout> {
        fn part(v: &Value) -> Option<Layout> {
            if let Some(view) = v.as_u64() {
                return Some(Layout::View(view as usize));
            }
            Some(Layout::Split {
                stacked: v["stacked"].as_bool()?,
                ratio: (v["ratio"].as_f64()? as f32).clamp(0.1, 0.9),
                first: Box::new(part(&v["first"])?),
                second: Box::new(part(&v["second"])?),
            })
        }
        let layout = part(v)?;
        let mut views = layout.views();
        let count = views.len();
        views.sort_unstable();
        views.dedup();
        (views.len() == count).then_some(layout)
    }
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
    /// Caret and anchor are byte offsets in the UTF-8 text, as Scintilla
    /// has them (a session read from a `session.xml`), not char indices.
    pub byte_offsets: bool,
    /// The folders of Folder as Workspace, when the window has its own
    /// (a folder opened in a new window). None: those of `config.xml`.
    pub folders: Option<Vec<String>>,
    /// How the views share the editor area. None: one view, or a session
    /// that does not tell.
    pub layout: Option<Layout>,
    /// The id of the saved workspace the window has open (File > Workspaces).
    pub workspace: Option<String>,
}

fn lines(v: &Value) -> Vec<usize> {
    v.as_array()
        .map(|a| {
            a.iter()
                .filter_map(|n| n.as_u64())
                .map(|n| n as usize)
                .collect()
        })
        .unwrap_or_default()
}

impl TabState {
    /// `text_file`: where the text is, when not in the JSON itself.
    fn to_value(&self, text_file: Option<&str>) -> Value {
        let mut v = json!({
            "name": self.name,
            "untitled": self.untitled,
            "text": self.text.as_deref().filter(|_| text_file.is_none()),
            "encoding": self.encoding,
            "eol": self.eol,
            "dirty": self.dirty,
            "caret": self.caret,
            "sync": self.sync,
            "anchor": self.anchor,
            "first_line": self.first_line,
            "lang": self.lang,
            "marks": self.marks,
            "folds": self.folds,
            "view": self.view,
            "shown": self.shown,
            "clone_of": self.clone_of,
            "read_only": self.read_only,
            "pinned": self.pinned,
            "colour": self.colour,
            "rtl": self.rtl,
            "disk": self.disk.map(|(time, size)| [time, size]),
        });
        if let Some(file) = text_file {
            v["text_file"] = json!(file);
        }
        if !self.history.is_empty() {
            v["history"] = json!(self.history);
        }
        if let Some(part) = &self.part {
            v["part"] = json!(part);
        }
        if let Some(shown_as) = &self.shown_as {
            v["shown_as"] = json!(shown_as);
        }
        if let Some(armor) = self.protected {
            v["protected"] = json!(armor);
        }
        v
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
            anchor: v["anchor"].as_u64().map(|n| n as usize),
            first_line: v["first_line"].as_u64().unwrap_or(0) as usize,
            lang: s("lang"),
            marks: lines(&v["marks"]),
            folds: lines(&v["folds"]),
            view: v["view"].as_u64().unwrap_or(0) as usize,
            shown: v["shown"].as_bool().unwrap_or(false),
            clone_of: v["clone_of"].as_u64().map(|n| n as usize),
            read_only: v["read_only"].as_bool().unwrap_or(false),
            pinned: v["pinned"].as_bool().unwrap_or(false),
            colour: v["colour"].as_u64().filter(|c| *c < 5).map(|c| c as u8),
            rtl: v["rtl"].as_bool().unwrap_or(false),
            disk: v["disk"][0].as_u64().zip(v["disk"][1].as_u64()),
            backup: None,
            part: s("part"),
            text_file: s("text_file").filter(|f| is_valid_id(f)),
            // all of them, or they are of no use
            history: (v["history"].as_array().into_iter().flatten())
                .map(|f| f.as_str().filter(|f| is_valid_id(f)).map(str::to_owned))
                .collect::<Option<_>>()
                .unwrap_or_default(),
            shown_as: v["shown_as"].as_array().map(|list| {
                list.iter()
                    .filter_map(|x| x.as_str().map(str::to_owned))
                    .collect()
            }),
            protected: v["protected"].as_bool(),
        }
    }

    /// True when the tab holds nothing worth keeping: an untouched "new 1".
    pub fn is_blank(&self) -> bool {
        self.name.is_none()
            && !self.dirty
            && self.text_file.is_none()
            && self.text.as_deref().unwrap_or("").is_empty()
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

    /// The session with its texts in it.
    pub fn to_json(&self) -> String {
        self.to_json_with(&[])
    }

    /// The session with the texts of the tabs that have one of
    /// `text_files` (by index) left to that file.
    fn to_json_with(&self, text_files: &[Option<String>]) -> String {
        let file = |i: usize| text_files.get(i).and_then(|f| f.as_deref());
        let tabs: Vec<Value> = (self.tabs.iter().enumerate())
            .map(|(i, t)| t.to_value(file(i)))
            .collect();
        let mut v = json!({
            "version": VERSION,
            "id": self.id,
            "updated_ms": self.updated_ms,
            "open": self.open,
            "active": self.active,
            "tabs": tabs,
        });
        if let Some(folders) = &self.folders {
            v["folders"] = json!(folders);
        }
        if let Some(layout) = &self.layout {
            v["layout"] = layout.to_value();
        }
        if let Some(workspace) = &self.workspace {
            v["workspace"] = json!(workspace);
        }
        v.to_string()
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
            byte_offsets: false,
            folders: root["folders"].as_array().map(|list| {
                list.iter()
                    .filter_map(|f| f.as_str().map(str::to_owned))
                    .collect()
            }),
            layout: Layout::from_value(&root["layout"]),
            workspace: root["workspace"]
                .as_str()
                .filter(|s| is_valid_id(s))
                .map(str::to_owned),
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

/// The version of a stored session; 0 when `text` does not tell.
#[cfg(not(target_arch = "wasm32"))]
fn version_of(text: &str) -> u64 {
    let root: Value = serde_json::from_str(text).unwrap_or_default();
    root["version"].as_u64().unwrap_or(0)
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
                    disk: Some((1_765_230_000_123_456_789, 12)),
                    ..tab(None)
                },
                TabState {
                    anchor: Some(1),
                    first_line: 7,
                    lang: Some("udl:Mine".into()),
                    marks: vec![1, 4],
                    folds: vec![2],
                    view: 1,
                    shown: true,
                    read_only: true,
                    pinned: true,
                    colour: Some(3),
                    rtl: true,
                    shown_as: Some(vec!["log".into()]),
                    ..tab(Some("/tmp/a.txt"))
                },
                TabState {
                    view: 0,
                    clone_of: Some(1),
                    ..tab(Some("/tmp/a.txt"))
                },
            ],
            byte_offsets: false,
            folders: Some(vec!["/tmp/project".into()]),
            workspace: Some("0123456789abcdef".into()),
            layout: Some(Layout::Split {
                stacked: true,
                ratio: 0.3,
                first: Box::new(Layout::View(1)),
                second: Box::new(Layout::Split {
                    stacked: false,
                    ratio: 0.71,
                    first: Box::new(Layout::View(0)),
                    second: Box::new(Layout::View(2)),
                }),
            }),
        };
        assert_eq!(
            Session::from_json(&s.to_json(), "ffffffffffffffff"),
            Some(s)
        );
    }

    #[test]
    fn a_damaged_layout_is_left_out() {
        for layout in [
            r#"{"stacked":true,"ratio":0.5,"first":0,"second":0}"#,
            r#"{"stacked":true,"ratio":0.5,"first":0}"#,
            r#""side by side""#,
        ] {
            let text = format!(r#"{{"tabs":[{{"name":"a"}}],"layout":{layout}}}"#);
            let s = Session::from_json(&text, "0000000000000001").unwrap();
            assert_eq!((s.layout, s.tabs.len()), (None, 1), "{layout}");
        }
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
