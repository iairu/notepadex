//! Sessions on disk: `<config dir>/sessions/<id>.json`, one file per
//! session, so that windows in separate processes never write the same file.
//!
//! The texts a session keeps are beside it, each in a file of its own:
//! `sessions/<id>/<text file>.txt`, plain UTF-8. A text that did not change is
//! not written again, and a damaged file costs one document. A text file is
//! never changed: a changed text gets a new file, then the JSON that names it
//! replaces the old one, and only then are the files nothing names any more
//! removed. A crash at any point leaves a JSON whose texts are all there.
//! Earlier versions had the texts in the JSON; such a session is read as it
//! is, and its texts get their files when it is stored next.
//!
//! A window that shows a session holds `<id>.lock` locked for as long as it
//! runs ([`Store::claim`]). The lock goes away with the process, even when it
//! crashes, so "is this session open somewhere" is always answered by the
//! operating system, never by a stale flag.

use crate::{is_valid_id, Session, TabState};
use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

/// `%APPDATA%\NotepadEX`, `~/Library/Application Support/NotepadEX` or
/// `$XDG_CONFIG_HOME/notepadex`; `NOTEPADEX_CONFIG_DIR` replaces it.
pub fn config_dir() -> Option<PathBuf> {
    let var = |name: &str| {
        std::env::var_os(name)
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
    };
    if let Some(dir) = var("NOTEPADEX_CONFIG_DIR") {
        return Some(dir);
    }
    if cfg!(windows) {
        Some(var("APPDATA")?.join("NotepadEX"))
    } else if cfg!(target_os = "macos") {
        Some(var("HOME")?.join("Library/Application Support/NotepadEX"))
    } else {
        let base = var("XDG_CONFIG_HOME").or_else(|| Some(var("HOME")?.join(".config")))?;
        Some(base.join("notepadex"))
    }
}

#[derive(Clone)]
pub struct Store {
    dir: PathBuf,
}

/// A session held by this process. Dropping it releases the session.
pub struct Claim {
    pub id: String,
    _lock: File,
}

impl Store {
    /// The sessions folder in the configuration folder.
    pub fn open_default() -> Option<Store> {
        Some(Store::at(config_dir()?.join("sessions")))
    }

    pub fn at(dir: impl Into<PathBuf>) -> Store {
        Store { dir: dir.into() }
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    fn file(&self, id: &str) -> PathBuf {
        self.dir.join(format!("{id}.json"))
    }

    /// The folder with the texts of a session.
    fn texts_dir(&self, id: &str) -> PathBuf {
        self.dir.join(id)
    }

    fn text_path(&self, id: &str, text_file: &str) -> PathBuf {
        self.texts_dir(id).join(format!("{text_file}.txt"))
    }

    /// Whether the session's text file is there.
    pub fn holds(&self, id: &str, text_file: &str) -> bool {
        is_valid_id(id) && is_valid_id(text_file) && self.text_path(id, text_file).is_file()
    }

    /// The text files of a session, oldest first.
    fn text_files(&self, id: &str) -> Vec<String> {
        let mut files: Vec<_> = fs::read_dir(self.texts_dir(id))
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|e| {
                let name = e.file_name().into_string().ok()?;
                let file = name.strip_suffix(".txt").filter(|f| is_valid_id(f))?;
                let changed = e.metadata().and_then(|m| m.modified()).ok();
                Some((changed, file.to_owned()))
            })
            .collect();
        files.sort();
        files.into_iter().map(|(_, f)| f).collect()
    }

    fn lock_file(&self, id: &str) -> PathBuf {
        self.dir.join(format!("{id}.lock"))
    }

    /// A session with its texts. A tab with a `text_file` but no `text` has
    /// one that could not be read.
    pub fn load(&self, id: &str) -> Option<Session> {
        self.load_without_texts(id).map(|s| self.with_texts(s))
    }

    fn load_without_texts(&self, id: &str) -> Option<Session> {
        if !is_valid_id(id) {
            return None;
        }
        let json = fs::read(self.file(id)).ok()?;
        match Session::from_json(&String::from_utf8_lossy(&json), id) {
            Some(s) => Some(s).filter(|s| s.id == id),
            None => self.rebuilt(id),
        }
    }

    /// A session whose JSON is damaged: its texts, as unsaved documents.
    fn rebuilt(&self, id: &str) -> Option<Session> {
        let files = self.text_files(id);
        let changed = fs::metadata(self.file(id)).and_then(|m| m.modified());
        let updated_ms = changed
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map_or(0, |d| d.as_millis() as u64);
        (!files.is_empty()).then(|| Session {
            updated_ms,
            tabs: (files.into_iter().enumerate())
                .map(|(i, file)| TabState {
                    untitled: format!("recovered {}", i + 1),
                    dirty: true,
                    text_file: Some(file),
                    ..Default::default()
                })
                .collect(),
            ..Session::new(id)
        })
    }

    fn with_texts(&self, mut session: Session) -> Session {
        for t in &mut session.tabs {
            if let (None, Some(file)) = (&t.text, &t.text_file) {
                // what is left of a damaged text is better than nothing
                t.text = fs::read(self.text_path(&session.id, file))
                    .ok()
                    .map(|bytes| match String::from_utf8(bytes) {
                        Ok(text) => text,
                        Err(e) => String::from_utf8_lossy(e.as_bytes()).into_owned(),
                    });
            }
        }
        session
    }

    /// Writes a session: a crash leaves the old one or the new. A tab whose
    /// `text_file` is there keeps it, and its `text` is not looked at; any
    /// other text is written. Returns the text file of each tab.
    pub fn save(&self, session: &Session) -> io::Result<Vec<Option<String>>> {
        if !is_valid_id(&session.id) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "bad session id",
            ));
        }
        fs::create_dir_all(&self.dir)?;
        let mut new = Vec::new();
        let saved = self.write_texts(session, &mut new).and_then(|files| {
            self.write_json(session, &files)?;
            Ok(files)
        });
        match &saved {
            Ok(files) => {
                for old in self.text_files(&session.id) {
                    if !files.iter().flatten().any(|f| *f == old) {
                        let _ = fs::remove_file(self.text_path(&session.id, &old));
                    }
                }
                // only when it is empty
                let _ = fs::remove_dir(self.texts_dir(&session.id));
            }
            // a full disk: what was written gives its room back
            Err(_) => {
                for file in new {
                    let _ = fs::remove_file(self.text_path(&session.id, &file));
                }
            }
        }
        saved
    }

    /// Writes the texts that have no file yet, and lists the new files in
    /// `new`, also when one of them fails.
    fn write_texts(
        &self,
        session: &Session,
        new: &mut Vec<String>,
    ) -> io::Result<Vec<Option<String>>> {
        let mut files = Vec::with_capacity(session.tabs.len());
        for t in &session.tabs {
            let held = (t.text_file.as_ref()).filter(|f| self.holds(&session.id, f));
            files.push(match (held, &t.text) {
                (Some(file), _) => Some(file.clone()),
                (None, Some(text)) if !text.is_empty() => {
                    let file = crate::new_id();
                    fs::create_dir_all(self.texts_dir(&session.id))?;
                    new.push(file.clone());
                    let mut f = File::create(self.text_path(&session.id, &file))?;
                    f.write_all(text.as_bytes())?;
                    f.sync_all()?;
                    Some(file)
                }
                _ => None,
            });
        }
        Ok(files)
    }

    fn write_json(&self, session: &Session, text_files: &[Option<String>]) -> io::Result<()> {
        let tmp = self.dir.join(format!("{}.json.tmp", session.id));
        let written = File::create(&tmp)
            .and_then(|mut f| {
                f.write_all(session.to_json_with(text_files).as_bytes())?;
                f.sync_all()
            })
            .and_then(|()| fs::rename(&tmp, self.file(&session.id)));
        if written.is_err() {
            // a full disk: the half of it gives its room back
            let _ = fs::remove_file(&tmp);
        }
        written
    }

    pub fn remove(&self, id: &str) {
        if is_valid_id(id) {
            let _ = fs::remove_file(self.file(id));
            let _ = fs::remove_file(self.lock_file(id));
            let _ = fs::remove_dir_all(self.texts_dir(id));
        }
    }

    /// Renames a session that could not be opened, and its texts, so that
    /// nothing touches them any more. Returns its new file.
    pub fn set_aside(&self, id: &str) -> PathBuf {
        let kept = self.dir.join(format!("{id}.json.damaged"));
        if is_valid_id(id) {
            let texts = self.dir.join(format!("{id}.damaged"));
            if fs::rename(self.file(id), &kept).is_ok() && self.texts_dir(id).is_dir() {
                // those of one set aside before, whose JSON was just replaced
                let _ = fs::remove_dir_all(&texts);
                let _ = fs::rename(self.texts_dir(id), &texts);
            }
        }
        kept
    }

    /// Renames a text file that could not be read, so that the next
    /// [`Store::save`] leaves it. None when there is no such file.
    pub fn set_text_aside(&self, id: &str, text_file: &str) -> Option<PathBuf> {
        if !self.holds(id, text_file) {
            return None;
        }
        let file = self.text_path(id, text_file);
        let kept = file.with_extension("txt.damaged");
        fs::rename(&file, &kept).ok().map(|()| kept)
    }

    /// Every stored session, most recently changed first. Their texts are
    /// left in their files.
    pub fn list(&self) -> Vec<Session> {
        let Ok(entries) = fs::read_dir(&self.dir) else {
            return Vec::new();
        };
        let mut sessions: Vec<Session> = entries
            .flatten()
            .filter_map(|e| {
                let name = e.file_name().into_string().ok()?;
                let id = name.strip_suffix(".json")?;
                self.load_without_texts(id)
            })
            .collect();
        sessions.sort_by(|a, b| b.updated_ms.cmp(&a.updated_ms).then(a.id.cmp(&b.id)));
        sessions
    }

    /// Takes a session for this process. None when another window holds it.
    pub fn claim(&self, id: &str) -> Option<Claim> {
        if !is_valid_id(id) {
            return None;
        }
        fs::create_dir_all(&self.dir).ok()?;
        let file = OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(self.lock_file(id))
            .ok()?;
        file.try_lock().ok()?;
        Some(Claim {
            id: id.to_owned(),
            _lock: file,
        })
    }

    /// True when a running window holds the session.
    pub fn is_held(&self, id: &str) -> bool {
        if !self.lock_file(id).exists() {
            return false;
        }
        match OpenOptions::new().write(true).open(self.lock_file(id)) {
            Ok(f) => f.try_lock().is_err(),
            Err(_) => false,
        }
    }

    /// The session a launch continues: the most recently changed one that
    /// was open at the last quit and that no running window holds. A window
    /// with folders of its own comes after the others: it is reopened
    /// beside them ([`Store::others_to_reopen`]).
    pub fn previous(&self) -> Option<Session> {
        let mut list = self.list();
        list.retain(|s| s.open && !self.is_held(&s.id));
        let i = list.iter().position(|s| s.folders.is_none()).unwrap_or(0);
        (i < list.len()).then(|| self.with_texts(list.swap_remove(i)))
    }

    /// The other sessions that were open at the last quit and that no
    /// window shows now: each gets a window of its own at launch.
    pub fn others_to_reopen(&self, except: &str) -> Vec<Session> {
        self.list()
            .into_iter()
            .filter(|s| s.id != except && s.open && !self.is_held(&s.id))
            // a window with folders of its own is worth it without documents
            .filter(|s| !s.is_empty() || s.folders.as_ref().is_some_and(|f| !f.is_empty()))
            .collect()
    }

    /// True when a window other than the one of `except` is running.
    pub fn other_window_running(&self, except: &str) -> bool {
        let Ok(entries) = fs::read_dir(&self.dir) else {
            return false;
        };
        entries.flatten().any(|e| {
            let name = e.file_name().into_string().unwrap_or_default();
            name.strip_suffix(".lock")
                .is_some_and(|id| id != except && is_valid_id(id) && self.is_held(id))
        })
    }

    /// Adds files to a stored session, for a launch that opens files while
    /// that session's window is closed.
    pub fn append_files(&self, id: &str, files: &[String], now_ms: u64) -> io::Result<()> {
        let mut session = self.load(id).unwrap_or_else(|| Session::new(id));
        session.append_files(files);
        session.open = true;
        session.updated_ms = now_ms;
        self.save(&session).map(|_| ())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_store(name: &str) -> Store {
        let dir = std::env::temp_dir().join(format!("nex-session-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        Store::at(dir)
    }

    fn session(id: &str, updated_ms: u64, open: bool) -> Session {
        Session {
            id: id.into(),
            updated_ms,
            open,
            active: 0,
            tabs: vec![TabState {
                name: Some(format!("/{id}.txt")),
                ..Default::default()
            }],
            ..Default::default()
        }
    }

    #[test]
    fn save_load_list() {
        let store = temp_store("list");
        assert!(store.list().is_empty());
        store.save(&session("000000000000000a", 1, true)).unwrap();
        store.save(&session("000000000000000b", 5, true)).unwrap();
        store.save(&session("000000000000000c", 9, false)).unwrap();
        let ids: Vec<String> = store.list().into_iter().map(|s| s.id).collect();
        assert_eq!(
            ids,
            ["000000000000000c", "000000000000000b", "000000000000000a"]
        );
        assert_eq!(store.previous().unwrap().id, "000000000000000b");
        let others: Vec<String> = store
            .others_to_reopen("000000000000000b")
            .into_iter()
            .map(|s| s.id)
            .collect();
        assert_eq!(others, ["000000000000000a"]);
        store.remove("000000000000000a");
        assert!(store.load("000000000000000a").is_none());
        let _ = fs::remove_dir_all(store.dir());
    }

    #[test]
    fn a_window_with_its_own_folders_comes_back_beside_the_main_one() {
        let store = temp_store("folders");
        let mut main = session("000000000000000a", 1, true);
        main.tabs.clear();
        let mut own = session("000000000000000b", 5, true);
        own.tabs.clear();
        own.folders = Some(vec!["/project/sub".into()]);
        store.save(&main).unwrap();
        store.save(&own).unwrap();
        // the main window goes on, though the other one changed last
        assert_eq!(store.previous().unwrap().id, main.id);
        // without documents too
        assert_eq!(store.others_to_reopen(&main.id), std::slice::from_ref(&own));
        // alone it is the one that goes on
        store.remove(&main.id);
        assert_eq!(store.previous(), Some(own));
        let _ = fs::remove_dir_all(store.dir());
    }

    #[test]
    fn claims_are_exclusive_and_skipped() {
        let store = temp_store("claim");
        store.save(&session("000000000000000a", 1, true)).unwrap();
        store.save(&session("000000000000000b", 5, true)).unwrap();
        let claim = store.claim("000000000000000b").unwrap();
        assert!(store.claim("000000000000000b").is_none());
        assert!(store.is_held("000000000000000b"));
        assert!(store.other_window_running("000000000000000a"));
        assert!(!store.other_window_running("000000000000000b"));
        // the held session is not the one a new launch continues
        assert_eq!(store.previous().unwrap().id, "000000000000000a");
        drop(claim);
        assert!(!store.is_held("000000000000000b"));
        assert_eq!(store.previous().unwrap().id, "000000000000000b");
        let _ = fs::remove_dir_all(store.dir());
    }

    #[test]
    fn append_to_closed_session() {
        let store = temp_store("append");
        store.save(&session("000000000000000a", 1, false)).unwrap();
        store
            .append_files("000000000000000a", &["/x.txt".into()], 7)
            .unwrap();
        let s = store.load("000000000000000a").unwrap();
        assert_eq!(s.tabs.len(), 2);
        assert_eq!(s.active, 1);
        assert!(s.open);
        assert_eq!(s.updated_ms, 7);
        let _ = fs::remove_dir_all(store.dir());
    }

    const ID: &str = "000000000000000a";

    fn with_texts(texts: &[&str]) -> Session {
        Session {
            tabs: (texts.iter().enumerate())
                .map(|(i, text)| TabState {
                    untitled: format!("new {}", i + 1),
                    text: Some((*text).into()),
                    dirty: true,
                    ..Default::default()
                })
                .collect(),
            ..Session::new(ID)
        }
    }

    fn texts(s: &Session) -> Vec<Option<&str>> {
        s.tabs.iter().map(|t| t.text.as_deref()).collect()
    }

    #[test]
    fn only_a_changed_text_is_written() {
        let store = temp_store("changed");
        let mut s = with_texts(&["one\r\n\u{e9}", "two", ""]);
        let first = store.save(&s).unwrap();
        assert!(first[0].is_some() && first[1].is_some() && first[2].is_none());
        let json = fs::read_to_string(store.file(ID)).unwrap();
        assert!(!json.contains("two"));
        assert_eq!(
            texts(&store.load(ID).unwrap()),
            [Some("one\r\n\u{e9}"), Some("two"), Some("")]
        );

        // the first is left as it is, without its text at hand
        s.tabs[0].text = None;
        s.tabs[0].text_file = first[0].clone();
        s.tabs[1].text = Some("two, changed".into());
        let second = store.save(&s).unwrap();
        assert_eq!(second[0], first[0]);
        assert_ne!(second[1], first[1]);
        assert_eq!(
            texts(&store.load(ID).unwrap()),
            [Some("one\r\n\u{e9}"), Some("two, changed"), Some("")]
        );
        // the old text is gone
        assert_eq!(store.text_files(ID).len(), 2);

        // a session loaded and saved keeps its files
        let loaded = store.load(ID).unwrap();
        assert_eq!(store.save(&loaded).unwrap(), second);
        // a file that is gone is written again
        fs::remove_file(store.text_path(ID, second[0].as_ref().unwrap())).unwrap();
        assert_ne!(store.save(&loaded).unwrap()[0], second[0]);
        assert_eq!(texts(&store.load(ID).unwrap()), texts(&loaded));

        s.tabs.clear();
        store.save(&s).unwrap();
        assert!(!store.texts_dir(ID).exists());
        let _ = fs::remove_dir_all(store.dir());
    }

    #[test]
    fn a_session_with_its_texts_inside_still_opens() {
        let store = temp_store("version3");
        fs::create_dir_all(store.dir()).unwrap();
        // as 0.6.7 wrote it
        let v3 = r#"{"active":1,"id":"000000000000000a","open":true,"updated_ms":7,"version":3,
            "tabs":[{"name":"/a.txt","untitled":"","text":"unsaved","encoding":"utf8","eol":"lf",
            "dirty":true,"caret":2,"disk":[5,6]},{"name":null,"untitled":"new 1","text":"note",
            "encoding":"utf8","eol":"crlf","dirty":true,"caret":0}]}"#;
        fs::write(store.file(ID), v3).unwrap();
        let mut old = store.previous().unwrap();
        assert_eq!(texts(&old), [Some("unsaved"), Some("note")]);
        let files = store.save(&old).unwrap();
        for (t, file) in old.tabs.iter_mut().zip(files) {
            t.text_file = file;
        }
        assert_eq!(store.load(ID), Some(old));
        let _ = fs::remove_dir_all(store.dir());
    }

    #[test]
    fn damage_costs_one_document() {
        let store = temp_store("damage");
        let files = store.save(&with_texts(&["one", "two", "three"])).unwrap();
        let file = |i: usize| files[i].as_deref().unwrap();
        fs::write(store.text_path(ID, file(0)), b"on\xff").unwrap();
        fs::remove_file(store.text_path(ID, file(1))).unwrap();
        let s = store.load(ID).unwrap();
        assert_eq!(texts(&s), [Some("on\u{fffd}"), None, Some("three")]);
        assert!(s.tabs[1].text_file.is_some());

        // one that is set aside outlives the next save
        assert!(store.set_text_aside(ID, file(1)).is_none());
        let kept = store.set_text_aside(ID, file(0)).unwrap();
        store.save(&s).unwrap();
        assert!(kept.exists());

        // without the list of documents, their texts come back
        fs::write(store.file(ID), "\0\0\0").unwrap();
        let s = store.previous().unwrap();
        let mut found = texts(&s);
        found.sort();
        assert_eq!(found, [Some("on\u{fffd}"), Some("three")]);
        assert!(s.tabs.iter().all(|t| t.dirty && t.name.is_none()));
        let _ = fs::remove_dir_all(store.dir());
    }

    #[test]
    fn a_save_that_fails_leaves_the_session() {
        let store = temp_store("fails");
        store.save(&with_texts(&["one"])).unwrap();
        // nothing can be written where a folder is
        fs::create_dir(store.dir().join(format!("{ID}.json.tmp"))).unwrap();
        assert!(store.save(&with_texts(&["two"])).is_err());
        assert_eq!(texts(&store.load(ID).unwrap()), [Some("one")]);
        assert_eq!(store.text_files(ID).len(), 1);
        let _ = fs::remove_dir_all(store.dir());
    }

    #[test]
    fn removed_and_set_aside_with_the_texts() {
        let store = temp_store("aside");
        store.save(&with_texts(&["one"])).unwrap();
        assert!(store.set_aside(ID).exists());
        assert!(store.load(ID).is_none() && !store.texts_dir(ID).exists());
        assert!(store.dir().join(format!("{ID}.damaged")).is_dir());
        store.save(&with_texts(&["two"])).unwrap();
        store.remove(ID);
        assert!(!store.texts_dir(ID).exists() && !store.file(ID).exists());
        let _ = fs::remove_dir_all(store.dir());
    }

    #[test]
    fn refuses_bad_ids() {
        let store = temp_store("bad");
        assert!(store.load("../x").is_none());
        assert!(store.claim("../x").is_none());
        assert!(store.save(&Session::new("../x")).is_err());
    }
}
