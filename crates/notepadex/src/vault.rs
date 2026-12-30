//! The keys this computer keeps for NotepadEX, and what is encrypted with
//! them: unsaved text in the stored sessions, changed workbooks that are in
//! no file yet, the keys of channels, and the passwords in
//! [`crate::passwords`].
//!
//! The keys are in the system's credential store ([`crate::agent::secrets`]),
//! each under an account of its own that is never written again. A file in
//! `keys` in the settings folder of this computer only names the account in
//! use. So two windows that make a key at the same time, or a lost file, cost
//! nothing: every sealed content names its key, and every key stays.
//!
//! What is encrypted must never be lost for it:
//!
//! * without a credential store (or with a locked one) content is stored as
//!   it was before there was encryption;
//! * sealed content whose key cannot be read is left alone, and told about;
//! * a settings folder chosen with `-settingsDir` is not encrypted: it may
//!   be on a stick that goes to another computer, which has no such keys.
//!
//! With a master password ([`crate::master_password`]) all of this is
//! encrypted everywhere, also without a credential store and in a chosen
//! folder: its keys are in [`MASTER`] in the same `keys` folder, which only
//! the password opens ([`nex_core::master`]), and go where the folder goes.
//! While a master password is set and not entered, nothing may be stored
//! readable instead: [`seal`] gives nothing and [`locked`] is true.
//!
//! While NotepadEX is locked ([`crate::away`]) none of these keys is in
//! memory ([`go_away`]). What is stored meanwhile is sealed with one key that
//! is only for that ([`Away`]): its file is sealed with the master password's,
//! so everything opens again, now or in the next run. What was sealed before
//! does not open until the password is entered.
//!
//! This keeps the text from other users, from backups and copies of the
//! disk, and from programs that look through files. A program that runs as
//! the user can still ask the credential store, like NotepadEX does.

use crate::agent::secrets;
use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use nex_core::age;
pub use nex_core::master::Ring;
pub use nex_core::master::{from_hex, hex};
use nex_core::master::{key_from_hex, Locked};
use nex_core::seal::{self, Key, KeyId};
use nex_core::secret::Wiped;
use nex_core::{TextKeys, TextKeysAgain};
use std::collections::HashMap;
use std::io::{Read, Write};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// The credential store may ask the user first. NotepadEX goes on without
/// an answer after this time.
const PATIENCE: Duration = Duration::from_secs(30);

/// The file that names the key of texts.
const TEXT_KEY: &str = "text-key";

/// The keys that the master password opens, and a second copy of them: with
/// this file, everything that is sealed would be lost.
const MASTER: &str = "master-password";
const MASTER_COPY: &str = "master-password.copy";
/// Held while the master password is set, changed or removed.
const MASTER_LOCK: &str = "master-password.lock";
/// Begins the names of those whose password was forgotten.
const FORGOTTEN: &str = "master-password.forgotten-";

/// The account of a key in the credential store, and the name of its file
/// where there is no store.
fn account(id: &KeyId) -> String {
    format!("text-key-{}", hex(id))
}

/// Begins a key's file that is sealed with the master key; any other has
/// the key itself.
const SEALED: &str = "sealed ";

pub fn random<const N: usize>() -> Option<[u8; N]> {
    let mut bytes = [0; N];
    getrandom::fill(&mut bytes).ok()?;
    Some(bytes)
}

// ----- the credential store and the files beside it -------------------------

/// Does `f` on another thread; none when it takes too long.
fn in_time<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> Option<T> {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::Builder::new()
        .name("credential store".into())
        .spawn(move || {
            let _ = tx.send(f());
        })
        .ok()?;
    rx.recv_timeout(PATIENCE).ok()
}

pub fn read_secret(account: &str) -> Option<String> {
    let account = account.to_owned();
    in_time(move || secrets::read_password(&account))?
}

/// True when the credential store has it: it was read back.
pub fn store_secret(account: &str, secret: &str, label: &'static str) -> bool {
    let (account, secret) = (account.to_owned(), Wiped::text(secret.to_owned()));
    in_time(move || secrets::store_password(&account, secret.as_str(), label).is_ok()) == Some(true)
}

/// A subfolder: the files of the settings folder itself are copied into a
/// cloud folder when the user chooses one, and these are of this computer.
fn dir() -> PathBuf {
    crate::app::local_config_dir().join("keys")
}

pub fn read_note(name: &str) -> Option<String> {
    let text = std::fs::read_to_string(dir().join(name)).ok()?;
    Some(text.trim().to_owned()).filter(|t| !t.is_empty())
}

/// There is such a file, even when it cannot be read.
pub fn has_note(name: &str) -> bool {
    !matches!(dir().join(name).try_exists(), Ok(false))
}

/// The names of the files.
pub fn notes() -> Vec<String> {
    let entries = std::fs::read_dir(dir()).into_iter().flatten().flatten();
    entries
        .filter_map(|e| e.file_name().into_string().ok())
        .collect()
}

/// True when there is no such file any more.
pub fn remove_note(name: &str) -> bool {
    let gone = std::fs::remove_file(dir().join(name));
    gone.is_ok() || !has_note(name)
}

/// Writes a file that only the user can read.
pub fn write_note(name: &str, text: &str) -> std::io::Result<()> {
    let dir = dir();
    std::fs::create_dir_all(&dir)?;
    let tmp = dir.join(format!("{name}.{}.tmp", std::process::id()));
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let written = options
        .open(&tmp)
        .and_then(|mut f| {
            f.write_all(text.as_bytes())?;
            f.sync_all()
        })
        .and_then(|()| nex_core::safe_write::rename(&tmp, &dir.join(name)));
    if written.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    written
}

// ----- the keys of texts ----------------------------------------------------

#[derive(Default)]
struct Keys {
    /// Those that were asked for; none for one that cannot be had.
    known: HashMap<KeyId, Option<Key>>,
    /// The one of the credential store that new content is sealed with, once
    /// it was looked for. None when there is none in this run.
    current: Option<Option<KeyId>>,
    /// Set while NotepadEX is locked: there is no other key then.
    away: Option<Away>,
    /// The key of the last [`Away`], for the next one of this run.
    narrow: Option<KeyId>,
}

/// What is stored while NotepadEX is locked is sealed with this.
struct Away {
    id: KeyId,
    key: Key,
    /// What its file has to be: the key, sealed with the master password's.
    file: String,
    /// The master password's keys, by which that opens.
    masters: Vec<KeyId>,
    written: bool,
}

impl Away {
    /// Its key, once it is certain that it can be had again.
    fn current(&mut self) -> Current {
        if !self.written {
            self.written = match held() {
                Held::Is(m) if m.ids == self.masters => {
                    write_checked(&account(&self.id), &self.file)
                }
                // the master password was removed in another window
                Held::Nothing => keep_open(&self.id, &self.key),
                _ => false,
            };
        }
        match self.written {
            true => Current::Key(self.id, self.key.clone()),
            false => Current::Locked,
        }
    }
}

static KEYS: Mutex<Option<Keys>> = Mutex::new(None);

/// What new content is stored with.
enum Current {
    Key(KeyId, Key),
    /// It is stored readable.
    Plain,
    /// It must not be stored: the master password was not entered.
    Locked,
}

/// What there is of a master password. Looked at each time: another window
/// may have set or removed it.
enum Held {
    Nothing,
    Is(Locked),
    Damaged,
}

fn held() -> Held {
    if !has_note(MASTER) && !has_note(MASTER_COPY) {
        return Held::Nothing;
    }
    [MASTER, MASTER_COPY]
        .into_iter()
        .find_map(|n| Locked::parse(&read_note(n)?))
        .map_or(Held::Damaged, Held::Is)
}

/// A settings folder that may go to another computer.
fn is_chosen_dir() -> bool {
    std::env::var_os("NOTEPADEX_CONFIG_DIR").is_some_and(|d| !d.is_empty())
}

/// The ids of the keys that have a file, and what is in it.
fn key_files() -> Vec<(KeyId, String)> {
    let entries = std::fs::read_dir(dir()).into_iter().flatten().flatten();
    entries
        .filter_map(|e| {
            let name = e.file_name().into_string().ok()?;
            let id = from_hex(name.strip_prefix("text-key-")?)?;
            Some((id, read_note(&name)?))
        })
        .collect()
}

impl Keys {
    fn get(&mut self, id: KeyId) -> Option<Key> {
        if let Some(away) = &self.away {
            return (away.id == id).then(|| away.key.clone());
        }
        if let Some(key) = self.known.get(&id) {
            return key.clone();
        }
        let key = match read_note(&account(&id)) {
            Some(file) => self.of_file(&file),
            None => match held() {
                // the credential store does not have it
                Held::Is(m) if m.ids.contains(&id) => return None,
                _ => {
                    let text = Wiped::text(read_secret(&account(&id)).unwrap_or_default());
                    key_from_hex(text.as_str())
                }
            },
        };
        self.known.insert(id, key.clone());
        key
    }

    /// The key in the content of a key's file.
    fn of_file(&mut self, file: &str) -> Option<Key> {
        let Some(sealed) = file.strip_prefix(SEALED) else {
            return key_from_hex(file);
        };
        let sealed = STANDARD.decode(sealed.trim()).ok()?;
        // sealed with one of the master password's
        let key = self.known.get(&seal::key_id(&sealed)?)?.as_ref()?;
        Key::from_slice(&Wiped(seal::open(key, &sealed)?))
    }

    /// Keeps a key of another computer under its id for the next runs: true
    /// once it is there.
    fn keep(&mut self, id: KeyId, key: Key) -> bool {
        if self.away.is_some() {
            return false;
        }
        let known = matches!(self.known.get(&id), Some(Some(k)) if *k == key);
        if known && self.is_master(&id) {
            return true;
        }
        // what is only known may be gone after this run
        let had = self.known.remove(&id);
        if self.get(id).as_ref() == Some(&key) {
            return true;
        }
        if let Some(had) = had {
            self.known.insert(id, had);
        }
        let file = match self.current() {
            Current::Locked => return false,
            Current::Key(master, with) if self.is_master(&master) => {
                let Some(file) = sealed_file(&master, &with, &key) else {
                    return false;
                };
                Some(file)
            }
            _ => None,
        };
        let kept = match file {
            Some(file) => write_checked(&account(&id), &file),
            None => keep_open(&id, &key),
        };
        if kept {
            self.known.insert(id, Some(key));
        }
        kept
    }

    fn is_master(&self, id: &KeyId) -> bool {
        matches!(held(), Held::Is(m) if m.ids.contains(id))
    }

    fn current(&mut self) -> Current {
        if let Some(away) = &mut self.away {
            return away.current();
        }
        match held() {
            Held::Nothing => {}
            Held::Damaged => return Current::Locked,
            Held::Is(m) => {
                return match self.known.get(&m.current()) {
                    Some(Some(key)) => Current::Key(m.current(), key.clone()),
                    _ => Current::Locked,
                }
            }
        }
        if cfg!(test) || is_chosen_dir() {
            return Current::Plain;
        }
        let id = match self.current {
            Some(id) => id,
            None => {
                let named = read_note(TEXT_KEY).and_then(|t| from_hex(&t));
                let id = named
                    .filter(|id| self.get(*id).is_some())
                    .or_else(|| self.make());
                self.current = Some(id);
                id
            }
        };
        match id.and_then(|id| Some((id, self.get(id)?))) {
            Some((id, key)) => Current::Key(id, key),
            None => Current::Plain,
        }
    }

    /// A new key, once the credential store has it.
    fn make(&mut self) -> Option<KeyId> {
        let (id, key): (KeyId, Key) = (random()?, Key::random()?);
        let text = Wiped::text(hex(&*key));
        if !store_secret(&account(&id), text.as_str(), KEY_LABEL) {
            return None;
        }
        write_note(TEXT_KEY, &hex(&id)).ok()?;
        self.known.insert(id, Some(key));
        Some(id)
    }

    /// The master password was entered.
    fn take(&mut self, ring: Ring) {
        if let Some(away) = self.away.take() {
            self.narrow = Some(away.id);
            self.known.insert(away.id, Some(away.key));
        }
        // those that could not be had may be there now
        self.known.retain(|_, key| key.is_some());
        for (id, key) in ring.0 {
            self.known.insert(id, Some(key));
        }
        MISSED.store(false, Relaxed);
        ENTERED.store(true, Relaxed);
    }

    /// The keys of the master password, when it was entered.
    fn ring(&self) -> Option<Ring> {
        if self.away.is_some() {
            return None;
        }
        let Held::Is(m) = held() else { return None };
        let key = |id: &KeyId| Some((*id, self.known.get(id)?.clone()?));
        m.ids.iter().map(key).collect::<Option<_>>().map(Ring)
    }

    /// Lets go of every key.
    fn go_away(&mut self) -> Option<(Check, TextKeys)> {
        let Held::Is(file) = held() else { return None };
        let ring = self.ring()?;
        let (master, with) = &ring.0[0];
        let used = self
            .narrow
            .and_then(|id| Some((id, self.known.get(&id)?.clone()?)));
        let (id, key) = match used {
            Some(used) => used,
            None => (random()?, Key::random()?),
        };
        let start = Key::random()?;
        let away = Away {
            id,
            file: sealed_file(master, with, &key)?,
            key,
            masters: file.ids.clone(),
            written: false,
        };
        let check = Check {
            proof: ring.proof(),
            file,
            start: seal::seal(master, with, &*start)?,
        };
        // (nothing below can fail: the keys are gone, or all are there)
        check.texts(&ring)?;
        *self = Keys {
            away: Some(away),
            ..Keys::default()
        };
        Some((check, TextKeys::new(start)))
    }
}

/// What is in the file of `key`, which `with` opens.
fn sealed_file(master: &KeyId, with: &Key, key: &Key) -> Option<String> {
    let sealed = seal::seal(master, with, &**key)?;
    Some(format!("{SEALED}{}", STANDARD.encode(sealed)))
}

const KEY_LABEL: &str = "NotepadEX unsaved text";

/// Keeps a key where no master password protects it: in the credential
/// store, or in a file that only the user can read.
fn keep_open(id: &KeyId, key: &Key) -> bool {
    let (account, key) = (account(id), Wiped::text(hex(&**key)));
    if !cfg!(test) && !is_chosen_dir() && store_secret(&account, key.as_str(), KEY_LABEL) {
        // one of a time without a store
        return remove_note(&account);
    }
    write_checked(&account, key.as_str())
}

/// Writes a file, and looks whether it is there.
fn write_checked(name: &str, text: &str) -> bool {
    write_note(name, text).is_ok() && read_note(name).as_deref() == Some(text.trim())
}

fn keys<R>(f: impl FnOnce(&mut Keys) -> R) -> R {
    let mut keys = KEYS.lock().unwrap_or_else(|e| e.into_inner());
    f(keys.get_or_insert_with(Keys::default))
}

// ----- the master password --------------------------------------------------

/// Something was to be sealed, and the master password was not entered:
/// another window has set it.
static MISSED: AtomicBool = AtomicBool::new(false);

static ENTERED: AtomicBool = AtomicBool::new(false);

pub fn missed() -> bool {
    MISSED.load(Relaxed)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Master {
    NotSet,
    /// Set, and entered in this run.
    Open,
    Locked,
    /// Its file cannot be read, and neither can the copy.
    Damaged,
}

pub fn master() -> Master {
    match held() {
        Held::Nothing => Master::NotSet,
        Held::Damaged => Master::Damaged,
        Held::Is(_) if keys(|k| k.ring()).is_some() => Master::Open,
        Held::Is(_) => Master::Locked,
    }
}

/// Whether a master password is set and was not entered. Nothing that
/// [`seal`] did not take may be stored then.
pub fn locked() -> bool {
    matches!(master(), Master::Locked | Master::Damaged)
}

/// No other window changes the master password while this is held.
fn alone() -> Result<std::fs::File, String> {
    let failed = |e: std::io::Error| format!("The settings folder cannot be written: {e}");
    std::fs::create_dir_all(dir()).map_err(failed)?;
    let mut options = std::fs::OpenOptions::new();
    let file = options.create(true).truncate(false).write(true);
    let file = file.open(dir().join(MASTER_LOCK)).map_err(failed)?;
    match file.try_lock() {
        Ok(()) => Ok(file),
        // a file system without locks
        Err(std::fs::TryLockError::Error(_)) => Ok(file),
        Err(std::fs::TryLockError::WouldBlock) => {
            Err("Another window of NotepadEX is changing the master password.".into())
        }
    }
}

const NOT_WRITTEN: &str = "The master password could not be stored in the settings folder.";
const NOT_SET: &str = "There is no master password any more.";
const DAMAGED: &str = "The file with the keys is damaged.";

fn held_now() -> Result<Locked, String> {
    match held() {
        Held::Is(m) => Ok(m),
        Held::Nothing => Err(NOT_SET.into()),
        Held::Damaged => Err(DAMAGED.into()),
    }
}

/// Stores the keys under a password, once it is certain that it opens them.
fn write_master(ring: &Ring, password: &str) -> Result<(), String> {
    let file = ring.lock(password).map_err(|e| e.to_string())?;
    let opens = Locked::parse(&file).and_then(|m| m.open(password).ok());
    if opens.as_ref() != Some(ring) || !write_checked(MASTER, &file) {
        return Err(NOT_WRITTEN.into());
    }
    // an older copy would still open with the older password
    if !write_checked(MASTER_COPY, &file) {
        remove_note(MASTER_COPY);
    }
    Ok(())
}

/// Sets the first master password. This and the functions below take
/// seconds: not in the thread of the window.
pub fn set_master(password: &str) -> Result<(), String> {
    let _alone = alone()?;
    if !matches!(held(), Held::Nothing) {
        return Err("Another window of NotepadEX has set a master password.".into());
    }
    let new = || Some((random()?, Key::random()?));
    let mut ring = Ring(vec![new().ok_or_else(|| age::Error::Random.to_string())?]);
    // keys that lie open in files, from a time after a master password
    let files = key_files();
    let open = |(id, file): &(KeyId, String)| Some((*id, key_from_hex(file)?));
    ring.0.extend(files.iter().filter_map(open));
    if let Err(e) = write_master(&ring, password) {
        // else the next start would ask for a password that nobody was told
        // is set
        remove_note(MASTER_COPY);
        remove_note(MASTER);
        return Err(e);
    }
    for (id, _) in &ring.0[1..] {
        remove_note(&account(id));
    }
    keys(|k| k.take(ring));
    Ok(())
}

/// Opens the keys with the password.
pub fn unlock(password: &str) -> Result<(), String> {
    let ring = held_now()?.open(password).map_err(|e| e.to_string())?;
    keys(|k| k.take(ring));
    Ok(())
}

/// Whether the master password was entered in this run. Does not look at
/// the disk: another window may have removed it since.
pub fn entered() -> bool {
    ENTERED.load(Relaxed)
}

/// What asks for the master password again while NotepadEX is locked
/// ([`crate::away`]). It has no key, and knows those that are right when it
/// sees them: a file that is deleted or put in the place of the right one
/// meanwhile opens nothing.
#[derive(Clone)]
pub struct Check {
    /// [`Ring::proof`] of the keys that were there.
    proof: Key,
    file: Locked,
    /// The start of the [`TextKeys`], sealed with the master password's key.
    start: Vec<u8>,
}

/// NotepadEX locks: lets go of all keys, until [`come_back`]. None, and
/// nothing changes, when no master password is set, or it was not entered.
/// Also gives the keys that texts in memory are to be encrypted with.
pub fn go_away() -> Option<(Check, TextKeys)> {
    keys(|k| k.go_away())
}

/// The keys are there again.
pub fn come_back(ring: Ring) {
    keys(|k| k.take(ring));
}

impl Check {
    /// The keys, when it is the right password. Takes seconds: not in the
    /// thread of the window.
    pub fn passes(&self, password: &str) -> Result<Ring, String> {
        let file = match held() {
            // it may have been changed in another window
            Held::Is(now) if now.ids == self.file.ids => now,
            // removed there: the one that was asked for until then
            _ => self.file.clone(),
        };
        let ring = file.open(password).map_err(|e| e.to_string())?;
        self.is_right(ring).ok_or(DAMAGED.into())
    }

    fn is_right(&self, ring: Ring) -> Option<Ring> {
        (ring.proof() == self.proof).then_some(ring)
    }

    /// What opens the texts that were encrypted since.
    pub fn texts(&self, ring: &Ring) -> Option<TextKeysAgain> {
        let start = Wiped(seal::open(&ring.0[0].1, &self.start)?);
        Key::from_slice(&start).map(TextKeysAgain::new)
    }

    /// The keys from the message of another window ([`hand`]) to this one,
    /// which has the secret `token`.
    pub fn handed(&self, token: &str, sealed: &str) -> Option<Ring> {
        let sealed = STANDARD.decode(sealed).ok()?;
        let text = Wiped(seal::open(&between_windows(&self.proof, token), &sealed)?);
        self.is_right(Ring::parse(text.as_str())?)
    }
}

fn between_windows(proof: &Key, token: &str) -> Key {
    proof.derive(format!("unlock {token}").as_bytes())
}

/// The keys for the window with the secret `token`, which is locked: only one
/// that had them when it was locked can open this.
pub fn hand(ring: &Ring, token: &str) -> Option<String> {
    const TO_WINDOW: KeyId = *b"a window";
    let key = between_windows(&ring.proof(), token);
    seal::seal(&TO_WINDOW, &key, &ring.to_text()).map(|s| STANDARD.encode(s))
}

/// The same for a window of an earlier version, which still has the keys and
/// only wants to hear that another one has them, too.
pub fn word(ring: &Ring, token: &str) -> String {
    use sha2::Digest;
    let mut digest = sha2::Sha256::new();
    digest.update(format!("notepadex unlock\n{token}\n"));
    digest.update(&*ring.to_text());
    hex(&digest.finalize())
}

/// Another password on the same keys.
pub fn change_master(old: &str, new: &str) -> Result<(), String> {
    let _alone = alone()?;
    let ring = held_now()?.open(old).map_err(|e| e.to_string())?;
    write_master(&ring, new)?;
    keys(|k| k.take(ring));
    Ok(())
}

/// Goes back to the credential store, or to none. What was sealed stays
/// readable: its keys are kept there, or in files where there is no store.
pub fn remove_master(password: &str) -> Result<(), String> {
    let _alone = alone()?;
    let ring = held_now()?.open(password).map_err(|e| e.to_string())?;
    keys(|k| {
        k.take(ring.clone());
        let mut all = ring.0;
        for (id, file) in key_files() {
            if file.starts_with(SEALED) {
                let key = k.of_file(&file).ok_or(DAMAGED)?;
                all.push((id, key));
            }
        }
        if !all.iter().all(|(id, key)| keep_open(id, key)) {
            return Err("The keys could not be stored without the password.".to_owned());
        }
        // the copy first: alone it would count
        if !remove_note(MASTER_COPY) || !remove_note(MASTER) {
            return Err("The master password could not be removed.".to_owned());
        }
        k.current = None;
        Ok(())
    })
}

/// Goes on without what the forgotten password protects. Nothing is deleted.
pub fn forget_master() -> Result<(), String> {
    let _alone = alone()?;
    let failed = || "The settings folder cannot be written.".to_owned();
    if has_note(MASTER) || has_note(MASTER_COPY) {
        let name = if has_note(MASTER) {
            MASTER
        } else {
            MASTER_COPY
        };
        let kept = format!("{FORGOTTEN}{}", hex(&random::<4>().ok_or_else(failed)?));
        std::fs::rename(dir().join(name), dir().join(kept)).map_err(|_| failed())?;
    }
    if !remove_note(MASTER_COPY) {
        return Err(failed());
    }
    MISSED.store(false, Relaxed);
    Ok(())
}

/// Whether no password will open what this key has sealed.
fn is_forgotten(id: &KeyId) -> bool {
    let entries = std::fs::read_dir(dir()).into_iter().flatten().flatten();
    entries
        .filter_map(|e| e.file_name().into_string().ok())
        .filter(|name| name.starts_with(FORGOTTEN))
        .filter_map(|name| Locked::parse(&read_note(&name)?))
        .any(|m| m.ids.contains(id))
}

/// In the environment of a window that gets the keys from the one that
/// opened it, on its standard input: nobody is asked twice.
const HANDED: &str = "NOTEPADEX_KEYS_FOLLOW";

/// Starts another window of NotepadEX, which need not ask for the master
/// password again.
pub fn start_window(command: &mut std::process::Command) -> std::io::Result<std::process::Child> {
    let Some(ring) = keys(|k| k.ring()) else {
        return command.spawn();
    };
    command.env(HANDED, "1").stdin(std::process::Stdio::piped());
    let mut child = command.spawn()?;
    if let Some(mut stdin) = child.stdin.take() {
        // without them it asks
        let _ = stdin.write_all(&ring.to_text());
    }
    Ok(child)
}

/// The keys of the master password, as another window has them.
#[cfg(test)]
pub fn ring() -> Option<Ring> {
    keys(|k| k.ring())
}

/// Whether NotepadEX is locked and has none of its keys.
pub fn is_away() -> bool {
    keys(|k| k.away.is_some())
}

/// How many keys are in memory.
#[cfg(test)]
pub fn keys_in_memory() -> usize {
    keys(|k| k.known.len() + usize::from(k.away.is_some()))
}

/// As in a new run.
#[cfg(test)]
pub fn forget() {
    ENTERED.store(false, Relaxed);
    keys(|k| *k = Keys::default());
}

/// A key of another computer, and what it has sealed.
#[cfg(test)]
pub fn keep_other(content: &[u8]) -> Option<Vec<u8>> {
    let (id, key) = (random()?, Key::random()?);
    import_key(id, key.clone()).then(|| seal::seal(&id, &key, content))?
}

/// Whether the window that opened this one gives it the keys.
#[cfg(windows)]
pub fn keys_follow() -> bool {
    std::env::var_os(HANDED).is_some()
}

/// The keys of the window that started this one.
fn take_handed() {
    if std::env::var_os(HANDED).is_none() {
        return;
    }
    // programs started from here have another standard input
    std::env::remove_var(HANDED);
    // (room for all of it: no copy stays behind when it grows)
    let mut text = Wiped(Vec::with_capacity(64 << 10));
    let read = std::io::stdin().take(64 << 10).read_to_end(&mut text.0);
    if let (Ok(_), Some(ring)) = (read, Ring::parse(text.as_str())) {
        keys(|k| k.take(ring));
    }
}

// ----- sealing and opening --------------------------------------------------

/// What came of opening content.
pub enum Opened {
    Content(Vec<u8>),
    /// Its key cannot be had now.
    Locked,
    Damaged,
}

/// The key `id`, for a backup that is to open on another computer.
pub fn export_key(id: KeyId) -> Option<Key> {
    keys(|k| k.get(id))
}

/// Keeps a key from the backup of another computer. The key that new content
/// is sealed with stays the one it was.
pub fn import_key(id: KeyId, key: Key) -> bool {
    keys(|k| k.keep(id, key))
}

/// The content sealed; none when it has to be stored as it is, or, when
/// [`locked`], not at all.
pub fn seal(content: &[u8]) -> Option<Vec<u8>> {
    let (id, key) = match keys(|k| k.current()) {
        Current::Key(id, key) => (id, key),
        Current::Plain => return None,
        Current::Locked => {
            MISSED.store(true, Relaxed);
            return None;
        }
    };
    let sealed = seal::seal(&id, &key, content)?;
    // nothing is replaced by what could not be opened again
    (*Wiped(seal::open(&key, &sealed)?) == *content).then_some(sealed)
}

/// What [`seal`] gives, or an error when nothing may be stored instead.
pub fn seal_or_refuse(content: &[u8]) -> std::io::Result<Option<Vec<u8>>> {
    match seal(content) {
        None if locked() => Err(std::io::Error::other(NOT_ENTERED)),
        sealed => Ok(sealed),
    }
}

const NOT_ENTERED: &str = "the master password was not entered";

/// Opens content that may be sealed.
pub fn open(content: Vec<u8>) -> Opened {
    let Some(id) = seal::key_id(&content) else {
        return Opened::Content(content);
    };
    match keys(|k| k.get(id)) {
        None if is_forgotten(&id) => Opened::Damaged,
        None => Opened::Locked,
        Some(key) => seal::open(&key, &content).map_or(Opened::Damaged, Opened::Content),
    }
}

/// Where the keys are, for messages.
pub fn store_name() -> &'static str {
    if locked() {
        "the storage that your master password protects"
    } else if cfg!(windows) {
        "the Windows Credential Manager"
    } else if cfg!(target_os = "macos") {
        "the macOS Keychain"
    } else {
        "the system's keyring"
    }
}

// ----- the texts of sessions ------------------------------------------------

struct Texts;

impl nex_session::store::Cipher for Texts {
    fn seal(&self, text: &[u8]) -> Option<Vec<u8>> {
        seal(text)
    }

    fn open(&self, sealed: &[u8]) -> Option<Vec<u8>> {
        // a file that ends up here is a sealed one: anything else is damaged
        seal::key_id(sealed)?;
        match open(sealed.to_vec()) {
            Opened::Content(text) => Some(text),
            _ => None,
        }
    }

    fn has_key(&self, head: &[u8]) -> bool {
        seal::key_id(head).is_none_or(|id| keys(|k| k.get(id)).is_some() || is_forgotten(&id))
    }

    fn may_store_plain(&self) -> bool {
        !locked()
    }
}

/// Start of the program: from here on unsaved text is encrypted.
pub fn install() {
    take_handed();
    nex_session::store::set_cipher(Arc::new(Texts));
}

/// What the user is told when sessions wait for their key.
pub fn locked_message(folder: &std::path::Path) -> String {
    if locked() {
        return format!(
            "Unsaved text of an earlier session is encrypted with your master password. Nothing was \
             deleted: the session opens again when you start NotepadEX and enter the password. \
             Until then it is kept in \"{}\".",
            folder.display()
        );
    }
    format!(
        "Unsaved text of an earlier session is encrypted, and its key could not be read from {}. \
         Nothing was deleted: the session opens again when NotepadEX starts and can read the key. \
         Until then it is kept in \"{}\".",
        store_name(),
        folder.display()
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_content_opens_as_it_is() {
        assert!(matches!(open(b"text".to_vec()), Opened::Content(t) if t == b"text"));
    }
}
