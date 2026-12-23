//! Sessions on disk: `<config dir>/sessions/<id>.json`, one file per
//! session, so that windows in separate processes never write the same file.
//!
//! A window that shows a session holds `<id>.lock` locked for as long as it
//! runs ([`Store::claim`]). The lock goes away with the process, even when it
//! crashes, so "is this session open somewhere" is always answered by the
//! operating system, never by a stale flag.

use crate::{is_valid_id, Session};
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

    fn lock_file(&self, id: &str) -> PathBuf {
        self.dir.join(format!("{id}.lock"))
    }

    pub fn load(&self, id: &str) -> Option<Session> {
        if !is_valid_id(id) {
            return None;
        }
        let text = fs::read_to_string(self.file(id)).ok()?;
        Session::from_json(&text, id).filter(|s| s.id == id)
    }

    /// Writes a session in one piece: a crash leaves the old one or the new.
    pub fn save(&self, session: &Session) -> io::Result<()> {
        if !is_valid_id(&session.id) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "bad session id",
            ));
        }
        fs::create_dir_all(&self.dir)?;
        let tmp = self.dir.join(format!("{}.json.tmp", session.id));
        let written = File::create(&tmp)
            .and_then(|mut f| {
                f.write_all(session.to_json().as_bytes())?;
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
        }
    }

    /// Every stored session, most recently changed first.
    pub fn list(&self) -> Vec<Session> {
        let Ok(entries) = fs::read_dir(&self.dir) else {
            return Vec::new();
        };
        let mut sessions: Vec<Session> = entries
            .flatten()
            .filter_map(|e| {
                let name = e.file_name().into_string().ok()?;
                let id = name.strip_suffix(".json")?;
                self.load(id)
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
        (i < list.len()).then(|| list.swap_remove(i))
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
        self.save(&session)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::TabState;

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

    #[test]
    fn refuses_bad_ids() {
        let store = temp_store("bad");
        assert!(store.load("../x").is_none());
        assert!(store.claim("../x").is_none());
        assert!(store.save(&Session::new("../x")).is_err());
    }
}
