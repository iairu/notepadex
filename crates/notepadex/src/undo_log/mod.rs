//! What takes back a replacement in files, kept on the disk: after a restart
//! or a crash, Undo Replace in Files (crate::replace_files) still works.
//!
//! Each replacement has a file in `replacements` in the settings folder of
//! this computer: [`MAGIC`], then frames, each a length (4 bytes, little
//! endian) and that many bytes. The first frame is the key of the file,
//! sealed by [`crate::vault`]; it is empty where the vault has no key, and
//! nothing is encrypted then, as with unsaved text. The others are
//! [`Record`]s. They are only ever added:
//!
//! * what takes back the changes of a file is there before the file is
//!   changed, so that a crash at any point leaves a way back;
//! * a frame cut short is the last one, and its file was not changed yet;
//! * it is flushed to the disk before the file is changed ([`Log::flush`]),
//!   so a power cut is no different.
//!
//! The window that made a replacement holds its file locked. The next start
//! takes over the files nobody holds. They are removed once undone, when
//! there are too many, and after [`KEPT`].

use crate::note_links::Move;
use crate::replace_files::Undo;
use crate::vault::{self, Opened};
use nex_core::seal::{self, Key};
use serde::{Deserialize, Serialize};
use std::fs::{File, OpenOptions, TryLockError};
use std::io::{Error, Read, Result, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard};
use std::time::Duration;

const MAGIC: &[u8; 8] = b"NEXUNDO1";
const EXTENSION: &str = "undo";
/// The records are sealed with the key in their own file.
const OWN_KEY: seal::KeyId = *b"thisfile";
/// How long a replacement can be undone.
const KEPT: Duration = Duration::from_secs(30 * 24 * 3600);

/// What a replacement was.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Head {
    /// When, in milliseconds since 1970.
    pub time: u64,
    pub needle: String,
    pub moves: Vec<Move>,
    pub structural: bool,
}

#[derive(Serialize, Deserialize)]
enum Record<U> {
    Head(Head),
    /// Its number, and what takes it back.
    File(u64, U),
    /// The file with this number was not changed after all.
    NotChanged(u64),
    /// An undo left only these to be undone.
    Left(Vec<u64>),
    /// A file or folder was moved.
    Moved(PathBuf, PathBuf),
    /// The replacement came to its end.
    Done,
}

struct Open {
    file: File,
    path: PathBuf,
    /// None: nothing is encrypted.
    key: Option<Key>,
}

struct State {
    /// None before there is something to keep.
    open: Option<Open>,
    head: Head,
    /// Why something could not be kept.
    failed: Option<String>,
    removed: bool,
    /// How many records were added.
    added: u64,
}

pub struct Log {
    next: AtomicU64,
    /// Documents that are in no file are kept too.
    untitled: bool,
    state: Mutex<State>,
    /// How many of the records are on the disk.
    flushed: Mutex<u64>,
}

fn folder() -> PathBuf {
    crate::app::local_config_dir().join("replacements")
}

impl Open {
    fn create(folder: &Path, head: &Head) -> Result<Open> {
        std::fs::create_dir_all(folder)?;
        let name = format!("{:013}-{}", head.time, crate::session::new_id());
        let path = folder.join(name).with_extension(EXTENSION);
        let mut options = OpenOptions::new();
        // (a file that is open for appending only cannot be locked on Windows)
        options.read(true).write(true).create_new(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
        let mut file = options.open(&path)?;
        let started = (|| {
            // a window that starts right now may look at it for a moment
            file.lock()?;
            let key: Key = Key::random().ok_or_else(|| Error::other("no random numbers"))?;
            let sealed = vault::seal_or_refuse(&*key)?;
            file.write_all(MAGIC)?;
            write_frame(&mut file, sealed.as_deref().unwrap_or_default())?;
            Ok(sealed.map(|_| key))
        })()
        .and_then(|key| {
            let path = path.clone();
            let mut open = Open { file, path, key };
            open.add(&Record::Head(head.clone()))?;
            Ok(open)
        });
        if started.is_err() {
            let _ = std::fs::remove_file(&path);
        }
        started
    }

    fn add(&mut self, record: &Record<&Undo>) -> Result<()> {
        let mut bytes = serde_json::to_vec(record)?;
        if let Some(key) = &self.key {
            bytes = seal::seal(&OWN_KEY, key, &bytes)
                .ok_or_else(|| Error::other("it could not be encrypted"))?;
        }
        let end = self.file.stream_position()?;
        let written = write_frame(&mut self.file, &bytes);
        if written.is_err() {
            // what comes after a part of a frame could not be read
            let _ = self.file.set_len(end);
            let _ = self.file.seek(SeekFrom::Start(end));
        }
        written
    }
}

fn write_frame(file: &mut File, bytes: &[u8]) -> Result<()> {
    let len = u32::try_from(bytes.len()).map_err(|_| Error::other("it is too large"))?;
    let mut frame = Vec::with_capacity(bytes.len() + 4);
    frame.extend(len.to_le_bytes());
    frame.extend(bytes);
    file.write_all(&frame)
}

impl Log {
    /// Nothing is on the disk before the first [`Log::add`], which may ask
    /// the credential store: not in the thread of the window.
    pub fn new(head: Head, untitled: bool) -> Log {
        Log {
            next: AtomicU64::new(0),
            untitled,
            state: Mutex::new(State {
                open: None,
                head,
                failed: None,
                removed: false,
                added: 0,
            }),
            flushed: Mutex::new(0),
        }
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The number of the next file.
    pub fn number(&self) -> u64 {
        self.next.fetch_add(1, Ordering::Relaxed)
    }

    /// Keeps what takes back the changes of a file; before it is changed.
    pub fn add(&self, undo: &Undo) {
        // like the session, which has no text of protected documents either
        if undo.is_protected() || (undo.is_untitled() && !self.untitled) {
            return;
        }
        let mut s = self.state();
        if s.removed {
            return;
        }
        if s.open.is_none() {
            match Open::create(&folder(), &s.head) {
                Ok(open) => s.open = Some(open),
                Err(e) => {
                    s.failed = Some(e.to_string());
                    return;
                }
            }
        }
        write(&mut s, &Record::File(undo.number(), undo));
    }

    /// Waits until the disk has all that was added. When several threads
    /// wait, one flush is enough for all of them.
    pub fn flush(&self) {
        let wanted = self.state().added;
        let mut flushed = self.flushed.lock().unwrap_or_else(|e| e.into_inner());
        if *flushed >= wanted {
            return;
        }
        let (file, added) = {
            let s = self.state();
            (s.open.as_ref().map(|o| o.file.try_clone()), s.added)
        };
        match file
            .transpose()
            .and_then(|f| f.map_or(Ok(()), |f| f.sync_data()))
        {
            Ok(()) => *flushed = added,
            Err(e) => self.state().failed = Some(e.to_string()),
        }
    }

    pub fn not_changed(&self, number: u64) {
        write(&mut self.state(), &Record::NotChanged(number));
    }

    /// Only these files are still to be undone.
    pub fn left(&self, numbers: Vec<u64>) {
        write(&mut self.state(), &Record::Left(numbers));
    }

    pub fn moved(&self, from: &Path, to: &Path) {
        let record = Record::Moved(from.to_path_buf(), to.to_path_buf());
        write(&mut self.state(), &record);
    }

    /// The replacement has ended. Returns why it cannot be undone (or not
    /// all of it) after a restart.
    pub fn done(&self) -> Option<String> {
        let mut s = self.state();
        write(&mut s, &Record::Done);
        if let Some(file) = s.open.as_ref().and_then(|o| o.file.try_clone().ok()) {
            // a power cut should not take it either
            std::thread::spawn(move || file.sync_all());
        }
        s.failed.clone()
    }

    /// It was undone, or is not to be undone any more.
    pub fn remove(&self) {
        let mut s = self.state();
        s.removed = true;
        if let Some(open) = s.open.take() {
            let _ = std::fs::remove_file(&open.path);
        }
    }
}

fn write(s: &mut State, record: &Record<&Undo>) {
    let Some(open) = &mut s.open else { return };
    s.added += 1;
    if let Err(e) = open.add(record) {
        s.failed = Some(e.to_string());
    }
}

/// Asks for the key now, in the background, so that a replacement made in
/// the thread of the window need not wait for the credential store.
pub fn warm_up() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        std::thread::spawn(|| vault::seal(b""));
    });
}

// ----- the next start -------------------------------------------------------

/// A replacement of an earlier run.
pub struct Found {
    pub head: Head,
    pub files: Vec<Undo>,
    pub log: Log,
    /// NotepadEX ended in the middle of it.
    pub cut_short: bool,
}

/// The replacements that no window holds, and whether one holds some.
pub fn take_over() -> (Vec<Found>, bool) {
    take_over_in(&folder())
}

pub(crate) fn take_over_in(folder: &Path) -> (Vec<Found>, bool) {
    let (mut found, mut held) = (Vec::new(), false);
    for entry in std::fs::read_dir(folder).into_iter().flatten().flatten() {
        let path = entry.path();
        if path.extension().is_none_or(|e| e != EXTENSION) {
            continue;
        }
        let Ok(file) = OpenOptions::new().read(true).write(true).open(&path) else {
            continue;
        };
        match file.try_lock() {
            Ok(()) => {}
            Err(TryLockError::WouldBlock) => {
                held = true;
                continue;
            }
            Err(TryLockError::Error(_)) => continue,
        }
        // another window has removed it since it was listed
        if !path.exists() {
            continue;
        }
        let age = file.metadata().and_then(|m| m.modified()).ok();
        if age.and_then(|t| t.elapsed().ok()).is_some_and(|a| a > KEPT) {
            let _ = std::fs::remove_file(&path);
            continue;
        }
        // one that cannot be read may only miss its key today: it stays
        // until it is too old
        let Some(one) = read(file, &path) else {
            continue;
        };
        if one.files.is_empty() {
            one.log.remove();
        } else {
            found.push(one);
        }
    }
    (found, held)
}

/// The next frame of `bytes`; none when it is cut short.
fn frame<'a>(bytes: &mut &'a [u8]) -> Option<&'a [u8]> {
    let (len, rest) = bytes.split_first_chunk::<4>()?;
    let (frame, rest) = rest.split_at_checked(u32::from_le_bytes(*len) as usize)?;
    *bytes = rest;
    Some(frame)
}

fn read(mut file: File, path: &Path) -> Option<Found> {
    let mut all = Vec::new();
    file.read_to_end(&mut all).ok()?;
    let mut rest = all.strip_prefix(MAGIC)?;
    let key: Option<Key> = match frame(&mut rest)? {
        [] => None,
        sealed => match vault::open(sealed.to_vec()) {
            Opened::Content(key) => Some(Key::from_slice(&nex_core::secret::Wiped(key))?),
            _ => return None,
        },
    };
    let mut head = None;
    let mut files: Vec<Undo> = Vec::new();
    let (mut next, mut done) = (0, false);
    let mut good = rest.len();
    while let Some(bytes) = frame(&mut rest) {
        let opened = match &key {
            Some(key) => seal::open(key, bytes),
            None => Some(bytes.to_vec()),
        };
        let record = opened.and_then(|b| serde_json::from_slice::<Record<Undo>>(&b).ok());
        good = rest.len();
        // a damaged one costs its file
        let Some(record) = record else { continue };
        match record {
            Record::Head(h) => head = Some(h),
            Record::File(number, undo) => {
                next = next.max(number + 1);
                files.push(undo.numbered(number));
            }
            Record::NotChanged(number) => files.retain(|u| u.number() != number),
            Record::Left(numbers) => files.retain(|u| numbers.contains(&u.number())),
            Record::Moved(from, to) => {
                let moves = head.iter_mut().flat_map(|h: &mut Head| &mut h.moves);
                crate::replace_files::follow_in(&mut files, moves, &from, &to);
            }
            Record::Done => done = true,
        }
    }
    let head = head?;
    // what is added comes after what could be read
    let end = (all.len() - good) as u64;
    file.set_len(end).ok()?;
    file.seek(SeekFrom::Start(end)).ok()?;
    let log = Log::new(head.clone(), true);
    log.next.store(next, Ordering::Relaxed);
    log.state().open = Some(Open {
        file,
        path: path.to_path_buf(),
        key,
    });
    Some(Found {
        head,
        files,
        log,
        cut_short: !done,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn comes_back_after_a_crash() {
        let dir = std::env::temp_dir().join(format!("nex-undo-log-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let undo = |path: &str| -> Undo {
            serde_json::from_value(serde_json::json!({
                "path": path, "name": path, "encoding": "1251",
                "edits": [[{ "start": 0, "end": 3 }, "cat"]],
                "before": 1, "after": u64::MAX, "large": false,
            }))
            .unwrap()
        };
        let head = Head {
            needle: "cat".into(),
            ..Default::default()
        };
        let mut open = Open::create(&dir, &head).unwrap();
        for (n, path) in ["/a/1", "/a/2", "/a/3"].iter().enumerate() {
            open.add(&Record::File(n as u64, &undo(path))).unwrap();
        }
        open.add(&Record::NotChanged(1)).unwrap();
        open.add(&Record::Moved("/a".into(), "/b".into())).unwrap();
        // the window that made it still runs
        let (found, held) = take_over_in(&dir);
        assert!(found.is_empty() && held);
        // it ends in the middle of a frame
        open.file.write_all(&[200, 0, 0, 0, b'{']).unwrap();
        drop(open);
        let (mut found, held) = take_over_in(&dir);
        assert!(!held);
        let one = found.pop().unwrap();
        assert!(one.cut_short && one.head == head);
        let numbers: Vec<u64> = one.files.iter().map(Undo::number).collect();
        assert_eq!((numbers, one.log.number()), (vec![0, 2], 3));
        let json = serde_json::to_value(&one.files[0]).unwrap();
        let moved = Path::new("/b").join("1"); // Windows: "/b\\1"
        assert_eq!(json["path"], moved.to_str().unwrap());
        assert_eq!(json["encoding"], "1251");
        assert_eq!(json["after"], u64::MAX);
        // what is added now is read too
        one.log.left(vec![2]);
        assert_eq!(one.log.done(), None);
        drop(one);
        // (the thread that flushes the file may still have it)
        std::thread::sleep(Duration::from_millis(500));
        let one = take_over_in(&dir).0.pop().unwrap();
        assert!(!one.cut_short && one.files.len() == 1);
        one.log.remove();
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
