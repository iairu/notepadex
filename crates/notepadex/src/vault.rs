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
//! This keeps the text from other users, from backups and copies of the
//! disk, and from programs that look through files. A program that runs as
//! the user can still ask the credential store, like NotepadEX does.

use crate::agent::secrets;
use nex_core::seal::{self, Key, KeyId};
use std::collections::HashMap;
use std::io::Write;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// The credential store may ask the user first. NotepadEX goes on without
/// an answer after this time.
const PATIENCE: Duration = Duration::from_secs(30);

/// The file that names the key of texts.
const TEXT_KEY: &str = "text-key";

fn account(id: &KeyId) -> String {
    format!("text-key-{}", hex(id))
}

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

pub fn from_hex<const N: usize>(text: &str) -> Option<[u8; N]> {
    let text = text.trim();
    if text.len() != 2 * N || !text.is_ascii() {
        return None;
    }
    let mut out = [0; N];
    for (i, b) in out.iter_mut().enumerate() {
        *b = u8::from_str_radix(&text[2 * i..2 * i + 2], 16).ok()?;
    }
    Some(out)
}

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
    let (account, secret) = (account.to_owned(), secret.to_owned());
    in_time(move || secrets::store_password(&account, &secret, label).is_ok()) == Some(true)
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
        .and_then(|()| std::fs::rename(&tmp, dir.join(name)));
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
    /// The one new content is sealed with, once it was looked for. None
    /// when there is none in this run.
    current: Option<Option<KeyId>>,
}

static KEYS: Mutex<Option<Keys>> = Mutex::new(None);

impl Keys {
    fn get(&mut self, id: KeyId) -> Option<Key> {
        *self.known.entry(id).or_insert_with(|| {
            let kept = read_note(&account(&id)).and_then(|t| from_hex(&t));
            kept.or_else(|| from_hex(&read_secret(&account(&id))?))
        })
    }

    /// Keeps a key of another computer: in the credential store, or where
    /// nothing is encrypted anyway in a file only the user can read.
    fn keep(&mut self, id: KeyId, key: Key) -> bool {
        if self.get(id) == Some(key) {
            return true;
        }
        let kept = (!stays_plain()
            && store_secret(&account(&id), &hex(&key), "NotepadEX unsaved text"))
            || write_note(&account(&id), &hex(&key)).is_ok();
        if kept {
            self.known.insert(id, Some(key));
        }
        kept
    }

    fn current(&mut self) -> Option<(KeyId, Key)> {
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
        }?;
        Some((id, self.get(id)?))
    }

    /// A new key, once the credential store has it.
    fn make(&mut self) -> Option<KeyId> {
        let (id, key): (KeyId, Key) = (random()?, random()?);
        if !store_secret(&account(&id), &hex(&key), "NotepadEX unsaved text") {
            return None;
        }
        write_note(TEXT_KEY, &hex(&id)).ok()?;
        self.known.insert(id, Some(key));
        Some(id)
    }
}

fn keys<R>(f: impl FnOnce(&mut Keys) -> R) -> R {
    let mut keys = KEYS.lock().unwrap_or_else(|e| e.into_inner());
    f(keys.get_or_insert_with(Keys::default))
}

/// What came of opening content.
pub enum Opened {
    Content(Vec<u8>),
    /// Its key cannot be had now.
    Locked,
    Damaged,
}

/// Nothing is encrypted in this run: a settings folder chosen with
/// `-settingsDir`, and the tests.
fn stays_plain() -> bool {
    cfg!(test) || std::env::var_os("NOTEPADEX_CONFIG_DIR").is_some_and(|d| !d.is_empty())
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

/// The keys are read again, as after a start.
#[cfg(test)]
pub fn forget() {
    *KEYS.lock().unwrap_or_else(|e| e.into_inner()) = None;
}

/// The content sealed; none when it has to be stored as it is.
pub fn seal(content: &[u8]) -> Option<Vec<u8>> {
    if stays_plain() {
        return None;
    }
    let (id, key) = keys(|k| k.current())?;
    let sealed = seal::seal(&id, &key, content)?;
    // nothing is replaced by what could not be opened again
    (seal::open(&key, &sealed)? == content).then_some(sealed)
}

/// Opens content that may be sealed.
pub fn open(content: Vec<u8>) -> Opened {
    let Some(id) = seal::key_id(&content) else {
        return Opened::Content(content);
    };
    match keys(|k| k.get(id)) {
        None => Opened::Locked,
        Some(key) => seal::open(&key, &content).map_or(Opened::Damaged, Opened::Content),
    }
}

/// Where the keys are, for messages.
pub fn store_name() -> &'static str {
    if cfg!(windows) {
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
        seal::key_id(head).is_none_or(|id| keys(|k| k.get(id)).is_some())
    }
}

/// Start of the program: from here on unsaved text is encrypted.
pub fn install() {
    nex_session::store::set_cipher(Arc::new(Texts));
}

/// What the user is told when sessions wait for their key.
pub fn locked_message(folder: &std::path::Path) -> String {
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
    fn hex_comes_back() {
        assert_eq!(from_hex(&hex(&[0, 9, 255])), Some([0, 9, 255]));
        assert_eq!(from_hex::<2>("00"), None);
        assert_eq!(from_hex::<1>("zz"), None);
        assert_eq!(from_hex::<1>("é"), None);
    }

    #[test]
    fn plain_content_opens_as_it_is() {
        assert!(matches!(open(b"text".to_vec()), Opened::Content(t) if t == b"text"));
    }
}
