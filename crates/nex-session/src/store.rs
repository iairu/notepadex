//! Sessions on disk: `<config dir>/sessions/<id>.json`, one file per
//! session, so that windows in separate processes never write the same file.
//!
//! The texts a session keeps are beside it, each in a file of its own:
//! `sessions/<id>/<text file>.txt`, plain UTF-8. A text that did not change is
//! not written again, and a damaged file costs one document. A text file is
//! never changed: a changed text gets a new file, then the JSON that names it
//! replaces the old one, and only then are the files nothing names any more
//! removed. Each of these steps is flushed to the disk before the next one
//! begins. A crash or a power cut at any point leaves a JSON whose texts are
//! all there.
//! Earlier versions had the texts in the JSON; such a session is read as it
//! is, and its texts get their files when it is stored next.
//!
//! With a [`Cipher`] the texts are encrypted, in `<text file>.sealed`. Text
//! that is not encrypted yet stays readable, and is encrypted when its session
//! is stored next. When the key cannot be had, new text is stored as before,
//! and a session with encrypted texts is left alone ([`Store::is_locked`]):
//! it opens once the key is there again.
//!
//! The changes of files too large to load are there too, in `<id>.edits`.
//! The program writes and removes these files itself (its
//! `huge_view/kept.rs`), and the session does not name them.
//!
//! The undo steps of the documents are beside the texts, in `<id>.undo`
//! ([`Store::write_history`]). They hold text that was deleted, so they are
//! only ever stored encrypted: without a key there are none. A session is as
//! good without them: when one is missing or its key cannot be had, the
//! document opens without its undo steps.
//!
//! A window that shows a session holds `<id>.lock` locked for as long as it
//! runs ([`Store::claim`]). The lock goes away with the process, even when it
//! crashes, so "is this session open somewhere" is always answered by the
//! operating system, never by a stale flag.

use crate::{is_valid_id, Session, TabState};
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};

/// Encrypts the texts of the sessions.
pub trait Cipher: Send + Sync {
    /// None when there is no key: the text is then stored as it is.
    fn seal(&self, text: &[u8]) -> Option<Vec<u8>>;
    /// None when it is damaged, or its key cannot be had.
    fn open(&self, sealed: &[u8]) -> Option<Vec<u8>>;
    /// Whether the key of a sealed text can be had, of which `head` is the
    /// beginning. True for one that is damaged: no key would help it.
    fn has_key(&self, head: &[u8]) -> bool;
    /// Whether a text that [`Cipher::seal`] did not take is stored as it is.
    /// Else its session cannot be stored.
    fn may_store_plain(&self) -> bool {
        true
    }
}

/// The beginning of a sealed text that [`Cipher::has_key`] gets.
const HEAD: u64 = 64;

/// What the files with the changes of a huge file end in.
pub const EDITS: &str = "edits";
/// Where in them the sealed key begins.
pub const EDITS_KEY: usize = 12;

/// Undo steps to be stored.
pub enum Steps {
    /// As they are: only a [`Cipher`] makes them fit for the disk.
    Readable(Vec<u8>),
    /// Encrypted already, with the password of their document.
    Sealed(Vec<u8>),
}

/// What the files with undo steps end in.
const HISTORY: &str = "undo";

static CIPHER: OnceLock<Arc<dyn Cipher>> = OnceLock::new();

/// What [`Store::open_default`] encrypts texts with, from now on.
pub fn set_cipher(cipher: Arc<dyn Cipher>) {
    let _ = CIPHER.set(cipher);
}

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
    cipher: Option<Arc<dyn Cipher>>,
}

/// A session held by this process. Dropping it releases the session.
pub struct Claim {
    pub id: String,
    _lock: File,
}

impl Store {
    /// The sessions folder in the configuration folder.
    pub fn open_default() -> Option<Store> {
        Some(Store {
            cipher: CIPHER.get().cloned(),
            ..Store::at(config_dir()?.join("sessions"))
        })
    }

    pub fn at(dir: impl Into<PathBuf>) -> Store {
        Store {
            dir: dir.into(),
            cipher: None,
        }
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

    /// The same text file when it is encrypted.
    fn sealed_path(&self, id: &str, text_file: &str) -> PathBuf {
        self.texts_dir(id).join(format!("{text_file}.sealed"))
    }

    /// The text file as it is on the disk, encrypted or not.
    fn held_path(&self, id: &str, text_file: &str) -> Option<PathBuf> {
        self.find_text(id, text_file).ok().flatten()
    }

    /// The same. An error when the drive cannot tell whether it is there.
    fn find_text(&self, id: &str, text_file: &str) -> io::Result<Option<PathBuf>> {
        if !is_valid_id(id) || !is_valid_id(text_file) {
            return Ok(None);
        }
        for path in [
            self.sealed_path(id, text_file),
            self.text_path(id, text_file),
        ] {
            match fs::metadata(&path) {
                Ok(m) if m.is_file() => return Ok(Some(path)),
                Ok(_) => {}
                Err(e) if e.kind() == io::ErrorKind::NotFound => {}
                Err(e) => return Err(e),
            }
        }
        Ok(None)
    }

    /// Whether the session's text file is there.
    pub fn holds(&self, id: &str, text_file: &str) -> bool {
        self.held_path(id, text_file).is_some()
    }

    /// Whether the text file is there and would be written the same way
    /// again: not one that is still to be encrypted.
    fn holds_as_written(&self, id: &str, text_file: &str) -> bool {
        self.held_path(id, text_file)
            .is_some_and(|p| self.cipher.is_none() || is_sealed(&p))
    }

    fn remove_text(&self, id: &str, text_file: &str) {
        let _ = fs::remove_file(self.sealed_path(id, text_file));
        let _ = fs::remove_file(self.text_path(id, text_file));
    }

    fn history_path(&self, id: &str, file: &str) -> PathBuf {
        self.texts_dir(id).join(format!("{file}.{HISTORY}"))
    }

    /// Whether the file with undo steps is there.
    pub fn holds_history(&self, id: &str, file: &str) -> bool {
        is_valid_id(id) && is_valid_id(file) && self.history_path(id, file).is_file()
    }

    /// Writes undo steps of a document to a new file, encrypted, and gives
    /// its name. The next [`Store::save`] removes it unless a tab names it.
    /// None when they cannot be encrypted: they are not stored then.
    pub fn write_history(&self, id: &str, steps: &Steps) -> io::Result<Option<String>> {
        if !is_valid_id(id) {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        let seal = |steps: &[u8]| self.cipher.as_ref().and_then(|c| c.seal(steps));
        let sealed = match steps {
            Steps::Readable(steps) => seal(steps),
            Steps::Sealed(steps) => seal(steps).or_else(|| Some(steps.clone())),
        };
        let Some(sealed) = sealed else {
            return Ok(None);
        };
        create_private_dir(&self.dir)?;
        create_private_dir(&self.texts_dir(id))?;
        let file = crate::new_id();
        let path = self.history_path(id, &file);
        let written = create_private(&path).and_then(|mut f| {
            f.write_all(&sealed)?;
            f.sync_all()
        });
        if written.is_err() {
            // a full disk: it gives its room back
            let _ = fs::remove_file(&path);
        }
        written.map(|()| Some(file))
    }

    pub fn remove_history(&self, id: &str, file: &str) {
        if self.holds_history(id, file) {
            let _ = fs::remove_file(self.history_path(id, file));
        }
    }

    /// What [`Store::write_history`] wrote: [`Steps::Sealed`] ones are still
    /// encrypted with their password, or, without their key, with that too.
    /// None when the file is missing, or [`Steps::Readable`] ones are damaged
    /// or their key cannot be had.
    pub fn read_history(&self, id: &str, file: &str, sealed: bool) -> Option<Vec<u8>> {
        if !self.holds_history(id, file) {
            return None;
        }
        let bytes = fs::read(self.history_path(id, file)).ok()?;
        let opened = self.cipher.as_ref().and_then(|c| c.open(&bytes));
        opened.or_else(|| sealed.then_some(bytes))
    }

    /// Removes the files with undo steps that no tab of the session names.
    fn remove_other_histories(&self, session: &Session) {
        let entries = fs::read_dir(self.texts_dir(&session.id));
        for entry in entries.into_iter().flatten().flatten() {
            let name = entry.file_name().into_string().unwrap_or_default();
            let ending = name.rsplit_once('.');
            let Some((file, _)) = ending.filter(|(_, e)| *e == HISTORY) else {
                continue;
            };
            if !(session.tabs.iter()).any(|t| t.history.iter().any(|f| f == file)) {
                let _ = fs::remove_file(entry.path());
            }
        }
    }

    /// The folder for the files with the changes of huge files, which is
    /// made when it is not there.
    pub fn edits_dir(&self, id: &str) -> io::Result<PathBuf> {
        if !is_valid_id(id) {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        create_private_dir(&self.dir)?;
        let dir = self.texts_dir(id);
        create_private_dir(&dir)?;
        Ok(dir)
    }

    /// The files with the changes of huge files of a session.
    pub fn edits(&self, id: &str) -> Vec<PathBuf> {
        if !is_valid_id(id) {
            return Vec::new();
        }
        let entries = fs::read_dir(self.texts_dir(id)).into_iter().flatten();
        let mut files: Vec<PathBuf> = entries
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|e| e == EDITS))
            .collect();
        files.sort();
        files
    }

    /// Whether a text of the session is encrypted and its key cannot be had
    /// now. Such a session must not be opened: its texts would be missing.
    pub fn is_locked(&self, session: &Session) -> bool {
        let files = session.tabs.iter().filter_map(|t| t.text_file.as_ref());
        let texts = files
            .filter_map(|f| self.held_path(&session.id, f))
            .filter(|p| is_sealed(p))
            .map(|p| (p, 0));
        let edits = self.edits(&session.id).into_iter();
        texts.chain(edits.map(|p| (p, EDITS_KEY))).any(|(p, skip)| {
            let mut head = Vec::new();
            let read =
                File::open(&p).and_then(|f| f.take(skip as u64 + HEAD).read_to_end(&mut head));
            let sealed = head.get(skip..).unwrap_or_default();
            match &self.cipher {
                Some(c) => read.is_ok() && !c.has_key(sealed),
                // (these may be there without a key)
                None => read.is_ok() && skip == 0,
            }
        })
    }

    /// The sessions that would come back at a launch, but are locked.
    pub fn locked(&self) -> Vec<Session> {
        let mut list = self.list();
        list.retain(|s| s.open && !self.is_held(&s.id) && self.is_locked(s));
        list
    }

    /// The text files of a session, oldest first.
    fn text_files(&self, id: &str) -> Vec<String> {
        let mut files: Vec<_> = fs::read_dir(self.texts_dir(id))
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|e| {
                let name = e.file_name().into_string().ok()?;
                let file = (name.strip_suffix(".txt"))
                    .or_else(|| name.strip_suffix(".sealed"))
                    .filter(|f| is_valid_id(f))?;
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
        let mut tries = TRIES;
        let json = patiently(
            &mut tries,
            |e| e.kind() != io::ErrorKind::NotFound,
            || fs::read(self.file(id)),
        )
        .ok()?;
        let json = String::from_utf8_lossy(&json);
        match Session::from_json(&json, id) {
            Some(s) => Some(s).filter(|s| s.id == id).map(|mut s| {
                self.bring_back_strays(&mut s, &json);
                s
            }),
            None => self.rebuilt(id),
        }
    }

    /// An earlier version does not know encrypted texts: it stores the session
    /// without them, and leaves their files. They come back as unsaved
    /// documents.
    fn bring_back_strays(&self, session: &mut Session, json: &str) {
        let known = |f: &String| session.tabs.iter().any(|t| t.text_file.as_ref() == Some(f));
        let strays: Vec<String> = (self.text_files(&session.id).into_iter())
            .filter(|f| self.sealed_path(&session.id, f).is_file() && !known(f))
            .collect();
        // else they are what a crash left of an older state
        if strays.is_empty() || crate::version_of(json) >= SEALS {
            return;
        }
        for (i, file) in strays.into_iter().enumerate() {
            session.tabs.push(recovered(i, file));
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
        // (the files of the changes in huge files know theirs themselves)
        (!files.is_empty() || !self.edits(id).is_empty()).then(|| Session {
            updated_ms,
            tabs: (files.into_iter().enumerate())
                .map(|(i, file)| recovered(i, file))
                .collect(),
            ..Session::new(id)
        })
    }

    fn with_texts(&self, mut session: Session) -> Session {
        // (for all of them together: the start waits for it)
        let mut tries = TRIES;
        for t in &mut session.tabs {
            if let (None, Some(file)) = (&t.text, &t.text_file) {
                let read = || self.read_text(&session.id, file);
                let bytes = patiently(&mut tries, |_| true, read).ok();
                let bytes = bytes.and_then(|(bytes, sealed)| match sealed {
                    true => self.cipher.as_ref()?.open(&bytes),
                    false => Some(bytes),
                });
                // what is left of a damaged text is better than nothing
                t.text = bytes.map(|bytes| match String::from_utf8(bytes) {
                    Ok(text) => text,
                    Err(e) => String::from_utf8_lossy(e.as_bytes()).into_owned(),
                });
            }
        }
        session
    }

    /// A text file as it is on the disk, and whether it is encrypted.
    fn read_text(&self, id: &str, text_file: &str) -> io::Result<(Vec<u8>, bool)> {
        let path = self.find_text(id, text_file)?;
        let path = path.ok_or(io::ErrorKind::NotFound)?;
        Ok((fs::read(&path)?, is_sealed(&path)))
    }

    /// Whether a text cannot be read now because its drive fails or is gone:
    /// it may be there again later. Not for one that is damaged or missing.
    pub fn is_out_of_reach(&self, id: &str, text_file: &str) -> bool {
        match self.read_text(id, text_file) {
            Ok(_) => false,
            Err(e) if e.kind() == io::ErrorKind::NotFound => !self.texts_dir(id).is_dir(),
            Err(_) => true,
        }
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
        create_private_dir(&self.dir)?;
        let mut new = Vec::new();
        let mut named = false;
        let saved = self.write_texts(session, &mut new).and_then(|files| {
            self.write_json(session, &files, &mut named)?;
            Ok(files)
        });
        match &saved {
            Ok(files) => {
                for old in self.text_files(&session.id) {
                    if !files.iter().flatten().any(|f| *f == old) {
                        self.remove_text(&session.id, &old);
                    }
                }
                self.remove_other_histories(session);
                // only when it is empty
                let _ = fs::remove_dir(self.texts_dir(&session.id));
            }
            // a drive that failed at the last moment: the JSON that is there may
            // be the new one, and needs them
            Err(_) if named => {}
            // a full disk: what was written gives its room back
            Err(_) => {
                for file in new {
                    self.remove_text(&session.id, &file);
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
            // a text at hand that is not encrypted yet is written again
            let held = match (&t.text_file, &t.text) {
                (Some(f), Some(_)) => Some(f).filter(|f| self.holds_as_written(&session.id, f)),
                // a drive that cannot be asked now may still have the text: the
                // session must not be stored without it
                (Some(f), None) => self.find_text(&session.id, f)?.map(|_| f),
                (None, _) => None,
            };
            files.push(match (held, &t.text) {
                (Some(file), _) => Some(file.clone()),
                (None, Some(text)) if !text.is_empty() => {
                    let file = crate::new_id();
                    create_private_dir(&self.texts_dir(&session.id))?;
                    new.push(file.clone());
                    let sealed = self.cipher.as_ref().and_then(|c| c.seal(text.as_bytes()));
                    let refused = |c: &Arc<dyn Cipher>| !c.may_store_plain();
                    if sealed.is_none() && self.cipher.as_ref().is_some_and(refused) {
                        return Err(io::Error::other("the text must not be stored readable"));
                    }
                    let (path, bytes) = match &sealed {
                        Some(sealed) => (self.sealed_path(&session.id, &file), &sealed[..]),
                        None => (self.text_path(&session.id, &file), text.as_bytes()),
                    };
                    let mut f = create_private(&path)?;
                    f.write_all(bytes)?;
                    f.sync_all()?;
                    Some(file)
                }
                _ => None,
            });
        }
        Ok(files)
    }

    /// `named` is set once the new JSON may have the name of the old one.
    fn write_json(
        &self,
        session: &Session,
        text_files: &[Option<String>],
        named: &mut bool,
    ) -> io::Result<()> {
        let tmp = self.dir.join(format!("{}.json.tmp", session.id));
        let written = create_private(&tmp)
            .and_then(|mut f| {
                f.write_all(session.to_json_with(text_files).as_bytes())?;
                f.sync_all()
            })
            .and_then(|()| {
                *named = true;
                fs::rename(&tmp, self.file(&session.id))
            })
            .and_then(|()| flush_name(&self.file(&session.id)));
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
        let file = self.held_path(id, text_file)?;
        let kept = file.with_extension(match is_sealed(&file) {
            true => "sealed.damaged",
            false => "txt.damaged",
        });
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
        create_private_dir(&self.dir).ok()?;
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
        list.retain(|s| s.open && !self.is_held(&s.id) && !self.is_locked(s));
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
            .filter(|s| {
                let has_folders = s.folders.as_ref().is_some_and(|f| !f.is_empty());
                !s.is_empty() || has_folders || !self.edits(&s.id).is_empty()
            })
            .filter(|s| !self.is_locked(s))
            .collect()
    }

    /// Encrypts the texts of the closed sessions, which no window would
    /// store again. The open ones do so by themselves.
    pub fn seal_closed(&self) {
        if self.cipher.is_none() {
            return;
        }
        let is_plain = |id: &str, t: &TabState| match &t.text_file {
            Some(f) => self.holds(id, f) && !self.holds_as_written(id, f),
            None => t.text.as_deref().is_some_and(|t| !t.is_empty()),
        };
        for s in self.list() {
            if s.open || !s.tabs.iter().any(|t| is_plain(&s.id, t)) {
                continue;
            }
            let Some(_claim) = self.claim(&s.id) else {
                continue;
            };
            // as it is now that nobody else has it
            if let Some(s) = self.load(&s.id).filter(|s| !s.open) {
                let _ = self.save(&s);
            }
        }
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

/// How often a file that cannot be read is tried again, and after how long: a
/// drive may fail for a moment.
const TRIES: u32 = 5;
const WAIT: std::time::Duration = std::time::Duration::from_millis(50);

/// Does `f` until it goes well, or fails in a way that is not `worth` another
/// try, or there are no `tries` left.
fn patiently<T>(
    tries: &mut u32,
    worth: impl Fn(&io::Error) -> bool,
    f: impl Fn() -> io::Result<T>,
) -> io::Result<T> {
    loop {
        match f() {
            Err(e) if *tries > 0 && worth(&e) => {
                *tries -= 1;
                std::thread::sleep(WAIT);
            }
            done => return done,
        }
    }
}

/// The version of the JSON since which texts can be encrypted.
const SEALS: u64 = 5;

fn is_sealed(path: &Path) -> bool {
    path.extension().is_some_and(|e| e == "sealed")
}

/// A document of which only the text is left.
fn recovered(i: usize, text_file: String) -> TabState {
    TabState {
        untitled: format!("recovered {}", i + 1),
        dirty: true,
        text_file: Some(text_file),
        ..Default::default()
    }
}

/// Creates (or empties) a file that other users of the computer cannot
/// read. On Windows the settings folder is the user's own already.
fn create_private(path: &Path) -> io::Result<File> {
    let mut options = OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    options.open(path)
}

/// Waits until the disk has the new name of a file: else a power cut brings
/// the old session back, whose texts are removed next. An error when the drive
/// failed. A file system that cannot flush a folder is none.
fn flush_name(path: &Path) -> io::Result<()> {
    // the folder has the names of its files
    #[cfg(unix)]
    let flushed = File::open(path.parent().unwrap_or(path)).and_then(|f| f.sync_all());
    // NTFS has them in its journal, which is flushed with any file
    #[cfg(not(unix))]
    let flushed = OpenOptions::new()
        .write(true)
        .open(path)
        .and_then(|f| f.sync_all());
    match flushed {
        Err(e) if drive_failed(&e) => Err(e),
        _ => Ok(()),
    }
}

/// Whether the drive does not work, is gone, or can no longer be written. (As
/// in nex-core's `safe_write`, but for the network.)
fn drive_failed(e: &io::Error) -> bool {
    // I/O error, no such address, no memory, no such device
    #[cfg(unix)]
    const FAILED: &[i32] = &[5, 6, 12, 19];
    // not ready, write fault, general failure, I/O error, not connected
    #[cfg(not(unix))]
    const FAILED: &[i32] = &[21, 29, 31, 1117, 1167];
    e.raw_os_error().is_some_and(|n| FAILED.contains(&n))
        || matches!(
            e.kind(),
            io::ErrorKind::NotFound
                | io::ErrorKind::ReadOnlyFilesystem
                | io::ErrorKind::StorageFull
                | io::ErrorKind::QuotaExceeded
        )
}

fn create_private_dir(path: &Path) -> io::Result<()> {
    fs::create_dir_all(path)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        // one of an earlier version, too; a file system without
        // permissions has none to set
        let _ = fs::set_permissions(path, fs::Permissions::from_mode(0o700));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Not a cipher at all: it only tells whether it was used.
    struct Turned {
        key: std::sync::atomic::AtomicBool,
    }

    impl Turned {
        fn has(&self) -> bool {
            self.key.load(std::sync::atomic::Ordering::Relaxed)
        }

        fn set(&self, has: bool) {
            self.key.store(has, std::sync::atomic::Ordering::Relaxed);
        }
    }

    impl Cipher for Turned {
        fn seal(&self, text: &[u8]) -> Option<Vec<u8>> {
            self.has().then(|| text.iter().map(|b| !b).collect())
        }

        fn open(&self, sealed: &[u8]) -> Option<Vec<u8>> {
            self.seal(sealed)
        }

        fn has_key(&self, _: &[u8]) -> bool {
            self.has()
        }
    }

    fn sealing(name: &str) -> (Store, Store, Arc<Turned>) {
        let plain = temp_store(name);
        let cipher = Arc::new(Turned { key: true.into() });
        let store = Store {
            cipher: Some(cipher.clone()),
            ..plain.clone()
        };
        (plain, store, cipher)
    }

    /// The files with the texts, by their ending.
    fn endings(store: &Store) -> Vec<String> {
        let mut all: Vec<String> = fs::read_dir(store.texts_dir(ID))
            .into_iter()
            .flatten()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .map(|n| n.split_once('.').unwrap().1.to_owned())
            .collect();
        all.sort();
        all
    }

    #[test]
    fn texts_of_an_earlier_version_are_encrypted_when_stored() {
        let (plain, store, _) = sealing("sealed");
        plain.save(&with_texts(&["one", "two"])).unwrap();
        let s = store.previous().unwrap();
        assert_eq!(texts(&s), [Some("one"), Some("two")]);
        store.save(&s).unwrap();
        assert_eq!(endings(&store), ["sealed", "sealed"]);
        let again = store.previous().unwrap();
        assert_eq!(texts(&again), texts(&s));
        // and are not written again after that
        let files = store.save(&again).unwrap();
        assert_eq!(files[0], again.tabs[0].text_file);
        let _ = fs::remove_dir_all(store.dir());
    }

    #[test]
    fn undo_steps_are_only_stored_encrypted() {
        let (plain, store, cipher) = sealing("history");
        assert_eq!(
            plain
                .write_history(ID, &Steps::Readable(b"steps".to_vec()))
                .unwrap(),
            None
        );
        assert!(!store.texts_dir(ID).exists());
        let file = store
            .write_history(ID, &Steps::Readable(b"steps".to_vec()))
            .unwrap()
            .unwrap();
        let other = store
            .write_history(ID, &Steps::Readable(b"others".to_vec()))
            .unwrap()
            .unwrap();
        let on_disk = fs::read(store.history_path(ID, &file)).unwrap();
        assert!(!on_disk.windows(5).any(|w| w == b"steps"));

        // a saved document has steps too
        let mut s = with_texts(&["one"]);
        s.tabs[0].history = vec![file.clone()];
        store.save(&s).unwrap();
        assert!(!store.holds_history(ID, &other));
        let again = store.previous().unwrap();
        assert_eq!(again.tabs[0].history, std::slice::from_ref(&file));
        assert_eq!(store.read_history(ID, &file, false).unwrap(), b"steps");
        // a session is not locked for them
        cipher.set(false);
        assert_eq!(store.read_history(ID, &file, false), None);
        assert_eq!(
            store
                .write_history(ID, &Steps::Readable(b"steps".to_vec()))
                .unwrap(),
            None
        );
        // those of a document with a password are encrypted already
        let own = Steps::Sealed(b"sealed".to_vec());
        for has_key in [false, true] {
            cipher.set(has_key);
            let file = store.write_history(ID, &own).unwrap().unwrap();
            assert_eq!(store.read_history(ID, &file, true).unwrap(), b"sealed");
        }
        let file = plain.write_history(ID, &own).unwrap().unwrap();
        assert_eq!(plain.read_history(ID, &file, true).unwrap(), b"sealed");
        // and they go with their document
        s.tabs[0].history.clear();
        store.save(&s).unwrap();
        assert_eq!(endings(&store), ["sealed"]);
        let _ = fs::remove_dir_all(store.dir());
    }

    #[test]
    fn a_locked_session_waits_for_its_key() {
        let (_, store, cipher) = sealing("locked");
        store.save(&with_texts(&["one"])).unwrap();
        cipher.set(false);
        assert!(store.previous().is_none());
        assert!(store.others_to_reopen("000000000000000b").is_empty());
        assert_eq!(store.locked().len(), 1);
        // files handed to it leave the text
        store.append_files(ID, &["/x.txt".into()], 7).unwrap();
        // a text of another session is stored as it is
        let mut other = with_texts(&["two"]);
        other.id = "000000000000000b".into();
        store.save(&other).unwrap();
        assert_eq!(texts(&store.previous().unwrap()), [Some("two")]);
        cipher.set(true);
        assert!(store.locked().is_empty());
        assert_eq!(texts(&store.load(ID).unwrap()), [Some("one"), None]);
        let _ = fs::remove_dir_all(store.dir());
    }

    #[test]
    fn changes_of_huge_files_wait_for_their_key_too() {
        let (_, store, cipher) = sealing("edits");
        let mut s = with_texts(&[]);
        s.tabs.push(TabState {
            name: Some("/huge.log".into()),
            ..Default::default()
        });
        store.save(&s).unwrap();
        let file = store.edits_dir(ID).unwrap().join("1.edits");
        fs::write(&file, b"NEXEDIT1    a sealed key").unwrap();
        assert!(store.previous().is_some());
        cipher.set(false);
        assert!(store.previous().is_none());
        assert_eq!(store.locked().len(), 1);
        cipher.set(true);
        // storing the session leaves them, also when its JSON is damaged
        store.save(&s).unwrap();
        fs::write(store.file(ID), "{").unwrap();
        assert_eq!(store.previous().unwrap().id, ID);
        assert_eq!(store.edits(ID), [file]);
        let _ = fs::remove_dir_all(store.dir());
    }

    #[test]
    fn an_earlier_version_in_between_costs_no_text() {
        let (_, store, _) = sealing("earlier");
        store.save(&with_texts(&["one"])).unwrap();
        // it does not know the file, and leaves it
        let v4 = r#"{"active":0,"id":"000000000000000a","open":true,"updated_ms":7,
            "version":4,"tabs":[{"name":"/a.txt"}]}"#;
        fs::write(store.file(ID), v4).unwrap();
        let s = store.previous().unwrap();
        assert_eq!(texts(&s), [None, Some("one")]);
        assert_eq!(s.tabs[1].untitled, "recovered 1");
        store.save(&s).unwrap();
        assert_eq!(texts(&store.previous().unwrap()), texts(&s));
        let _ = fs::remove_dir_all(store.dir());
    }

    #[test]
    fn closed_sessions_are_encrypted_too() {
        let (plain, store, _) = sealing("closed");
        let mut s = with_texts(&["one"]);
        s.open = false;
        plain.save(&s).unwrap();
        store.seal_closed();
        assert_eq!(endings(&store), ["sealed"]);
        let s = store.load(ID).unwrap();
        assert!(!s.open);
        assert_eq!(texts(&s), [Some("one")]);
        let _ = fs::remove_dir_all(store.dir());
    }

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
