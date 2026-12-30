//! End-to-end encryption of what is in the cloud: the keys, and how
//! contents and names are sealed. See `engine/encryption.rs` for how it is
//! turned on and off.
//!
//! * A random master key, made when encryption is turned on, is in the
//!   cloud as `/encrypted/v1/key.json`, locked with the user's password in
//!   the age format (scrypt and ChaCha20-Poly1305, [`nex_core::age`]).
//!   Changing the password locks the same key again.
//! * Contents and names are sealed with keys derived from it, without
//!   random numbers: the nonce is a keyed hash of the content (the SIV
//!   construction). The same content gives the same bytes, so that the hash
//!   the service reports of a sealed file still tells whether a file here
//!   is the same, without a download. What this gives away is that two
//!   files are equal.
//!
//! The service still sees how many files there are, how large they are and
//! when they change, and the random ids of documents, sessions and folders.
//! That it withholds files or brings back old ones is noticed: `newest.rs`.

use crate::platform::SyncError;
use base64::engine::general_purpose::STANDARD;
use base64::Engine as _;
use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::ChaCha20Poly1305;
use hkdf::Hkdf;
use hmac::{Hmac, Mac};
use nex_core::secret::{Key, Wiped};
use serde::{Deserialize, Serialize};
use sha2::Sha256;
use unicode_normalization::UnicodeNormalization as _;

/// Where the encrypted files are. Older versions of NotepadEX ignore it:
/// it is deeper than documents.
pub(crate) const ROOT: &str = "/encrypted/v1";
pub(crate) const KEY_PATH: &str = "/encrypted/v1/key.json";

const MAGIC: &[u8; 8] = b"NEXSYNC1";
const SIV: usize = 32;
const TAG: usize = 16;
/// How much larger a sealed content is.
pub(crate) const OVERHEAD: usize = MAGIC.len() + SIV + TAG;
const NAME_SIV: usize = 16;
/// Services take names of up to 255 characters: a longer sealed name goes
/// on in a folder below, after a "-".
const PIECE: usize = 200;

/// Paths compare without case, and however accents are written.
pub(crate) fn fold(path: &str) -> String {
    path.nfc().collect::<String>().to_lowercase()
}

/// What a file that does not open with the key fails with.
pub(crate) fn damaged() -> SyncError {
    SyncError::Api {
        status: 422,
        summary: "a file cannot be decrypted: it is damaged, or was encrypted with another key"
            .into(),
    }
}

pub(crate) fn is_damaged(e: &SyncError) -> bool {
    matches!(e, SyncError::Api { status: 422, .. })
}

type Mac256 = Hmac<Sha256>;

fn mac(key: &[u8; 32], parts: &[&[u8]]) -> Mac256 {
    let mut mac = <Mac256 as KeyInit>::new_from_slice(key).expect("any length is a key");
    for part in parts {
        // The lengths, so that no two lists of parts look the same.
        mac.update(&(part.len() as u64).to_be_bytes());
        mac.update(part);
    }
    mac
}

fn mac_bytes(key: &[u8; 32], parts: &[&[u8]]) -> [u8; 32] {
    mac(key, parts).finalize().into_bytes().into()
}

/// The keys of an encrypted cloud folder. They stay in memory while NotepadEX
/// is locked, because syncing goes on: they open the files in the cloud
/// folder, and nothing else.
#[derive(Clone)]
pub(crate) struct Keys {
    master: Key,
    /// Names the key, without telling anything about it.
    id: String,
    content_mac: Key,
    content_key: Key,
    name_mac: Key,
    name_key: Key,
    state_mac: Key,
}

impl std::fmt::Debug for Keys {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Keys({})", self.id)
    }
}

impl Keys {
    pub fn new(master: Key) -> Keys {
        let hkdf = Hkdf::<Sha256>::new(Some(b"notepadex cloud sync v1"), &*master);
        let derive = |what: &str| {
            let mut out = Key::zero();
            hkdf.expand(what.as_bytes(), &mut *out)
                .expect("32 bytes can be derived");
            out
        };
        Keys {
            id: crate::hash::hex(&derive("id")[..8]),
            content_mac: derive("content mac"),
            content_key: derive("content key"),
            name_mac: derive("name mac"),
            name_key: derive("name key"),
            state_mac: derive("state mac"),
            master,
        }
    }

    pub fn id(&self) -> &str {
        &self.id
    }

    pub fn to_text(&self) -> String {
        STANDARD.encode(*self.master)
    }

    pub fn from_text(text: &str) -> Option<Keys> {
        let master = Wiped(STANDARD.decode(text).ok()?);
        Key::from_slice(&master).map(Keys::new)
    }

    /// The master key locked with a password.
    fn lock(&self, password: &str) -> Result<String, String> {
        let bytes = nex_core::age::encrypt(&Wiped::text(self.to_text()), password, true)
            .map_err(|e| e.to_string())?;
        String::from_utf8(bytes).map_err(|e| e.to_string())
    }

    /// Seals a content. `context` says what it is: it opens as nothing
    /// else.
    pub fn seal(&self, context: &str, plain: &[u8]) -> Vec<u8> {
        let siv = mac_bytes(&self.content_mac, &[context.as_bytes(), plain]);
        let key = mac_bytes(&self.content_key, &[&siv]);
        // (Each key seals one content only, so the nonce can be fixed.)
        let sealed = ChaCha20Poly1305::new_from_slice(&key)
            .expect("the key has 32 bytes")
            .encrypt(
                &[0u8; 12].into(),
                Payload {
                    msg: plain,
                    aad: MAGIC,
                },
            )
            .expect("contents are far smaller than the limit");
        let mut out = Vec::with_capacity(plain.len() + OVERHEAD);
        out.extend_from_slice(MAGIC);
        out.extend_from_slice(&siv);
        out.extend_from_slice(&sealed);
        out
    }

    pub fn open(&self, context: &str, sealed: &[u8]) -> Option<Vec<u8>> {
        let rest = sealed.strip_prefix(MAGIC)?;
        let (siv, sealed) = rest.split_at_checked(SIV)?;
        let key = mac_bytes(&self.content_key, &[siv]);
        let plain = ChaCha20Poly1305::new_from_slice(&key)
            .ok()?
            .decrypt(
                &[0u8; 12].into(),
                Payload {
                    msg: sealed,
                    aad: MAGIC,
                },
            )
            .ok()?;
        mac(&self.content_mac, &[context.as_bytes(), &plain])
            .verify_slice(siv)
            .ok()?;
        Some(plain)
    }

    /// Encrypts or decrypts a name.
    fn name_stream(&self, siv: &[u8], name: &mut [u8]) {
        for (i, block) in name.chunks_mut(32).enumerate() {
            let pad = mac_bytes(&self.name_key, &[siv, &(i as u64).to_be_bytes()]);
            for (b, p) in block.iter_mut().zip(pad) {
                *b ^= p;
            }
        }
    }

    fn seal_name(&self, place: &str, name: &str) -> String {
        let siv = mac_bytes(&self.name_mac, &[place.as_bytes(), name.as_bytes()]);
        let mut out = siv[..NAME_SIV].to_vec();
        let mut hidden = name.as_bytes().to_vec();
        self.name_stream(&siv[..NAME_SIV], &mut hidden);
        out.extend_from_slice(&hidden);
        let text = base32(&out);
        let pieces: Vec<&str> = text
            .as_bytes()
            .chunks(PIECE)
            .map(|c| std::str::from_utf8(c).expect("base32 is ASCII"))
            .collect();
        pieces.join("/-")
    }

    fn open_name(&self, place: &str, sealed: &str) -> Option<String> {
        let bytes = unbase32(&sealed.replace("/-", ""))?;
        let (siv, hidden) = bytes.split_at_checked(NAME_SIV)?;
        let mut name = hidden.to_vec();
        self.name_stream(siv, &mut name);
        mac(&self.name_mac, &[place.as_bytes(), &name])
            .verify_truncated_left(siv)
            .ok()?;
        String::from_utf8(name).ok()
    }

    /// Where the file at a path of the engine is in the cloud.
    pub fn seal_path(&self, path: &str) -> String {
        match split(path) {
            (place, Some(name)) => {
                format!("{ROOT}{place}/{}", self.seal_name(&fold(place), name))
            }
            (place, None) => format!("{ROOT}{place}"),
        }
    }

    /// The path of the engine that a file of the cloud, below [`ROOT`],
    /// stands for.
    pub fn open_path(&self, path: &str) -> Option<String> {
        let path = path
            .get(..ROOT.len())
            .filter(|root| root.eq_ignore_ascii_case(ROOT))
            .and_then(|_| path.get(ROOT.len()..))?;
        match split(path) {
            (place, Some(name)) => Some(format!("{place}/{}", self.open_name(&fold(place), name)?)),
            (place, None) => Some(place.to_owned()),
        }
    }

    fn state_mac(&self, state: KeyState) -> String {
        STANDARD.encode(mac_bytes(&self.state_mac, &[state.name().as_bytes()]))
    }
}

/// What a content is, by its path: see [`Keys::seal`]. Documents and the
/// files of folders are the same kind, since a document can be a file of a
/// folder.
pub(crate) fn context(path: &str) -> String {
    let path = fold(path);
    let first = path.trim_start_matches('/').split('/').next();
    match first {
        Some("settings" | "sessions") => path,
        Some("folders") if split(&path).1.is_none() => path,
        _ => FILE.to_owned(),
    }
}

pub(crate) const FILE: &str = "file";

/// Splits a path into the part that is not secret (ids and fixed names)
/// and the name that is.
fn split(path: &str) -> (&str, Option<&str>) {
    let rest = path.trim_start_matches('/');
    let first = rest.split('/').next().unwrap_or_default();
    // How many parts are not secret.
    let clear = if first.eq_ignore_ascii_case("sessions") {
        return (path, None);
    } else if first.eq_ignore_ascii_case("settings") {
        2
    } else if first.eq_ignore_ascii_case("folders") {
        let what = rest.split('/').nth(3);
        if !what.is_some_and(|w| w.eq_ignore_ascii_case("files")) {
            return (path, None);
        }
        4
    } else {
        1
    };
    let start = path.len() - rest.len();
    match rest.match_indices('/').nth(clear - 1) {
        Some((at, _)) if at + 1 < rest.len() => {
            (&path[..start + at], Some(&path[start + at + 1..]))
        }
        _ => (path, None),
    }
}

/// True for a path below [`ROOT`]'s first folder.
pub(crate) fn is_encrypted_path(path: &str) -> bool {
    let first = path.trim_start_matches('/').split('/').next();
    first.is_some_and(|f| f.eq_ignore_ascii_case("encrypted"))
}

const ALPHABET: &[u8; 32] = b"abcdefghijklmnopqrstuvwxyz234567";

/// Lowercase letters and digits, since services ignore the case of names.
fn base32(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 8 / 5 + 1);
    let (mut buffer, mut bits) = (0u32, 0);
    for b in bytes {
        buffer = (buffer << 8) | u32::from(*b);
        bits += 8;
        while bits >= 5 {
            bits -= 5;
            out.push(ALPHABET[(buffer >> bits) as usize & 31] as char);
        }
        buffer &= (1 << bits) - 1;
    }
    if bits > 0 {
        out.push(ALPHABET[(buffer << (5 - bits)) as usize & 31] as char);
    }
    out
}

fn unbase32(text: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(text.len() * 5 / 8);
    let (mut buffer, mut bits) = (0u32, 0);
    for c in text.bytes() {
        let c = c.to_ascii_lowercase();
        let value = ALPHABET.iter().position(|a| *a == c)?;
        buffer = (buffer << 5) | value as u32;
        bits += 5;
        if bits >= 8 {
            bits -= 8;
            out.push((buffer >> bits) as u8);
        }
        buffer &= (1 << bits) - 1;
    }
    Some(out)
}

/// How far encryption is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum KeyState {
    /// What is in the cloud is being encrypted: the readable files are the
    /// ones that count.
    TurningOn,
    On,
    /// It is being decrypted: the encrypted files are the ones that count.
    TurningOff,
}

impl KeyState {
    fn name(self) -> &'static str {
        match self {
            KeyState::TurningOn => "turning_on",
            KeyState::On => "on",
            KeyState::TurningOff => "turning_off",
        }
    }
}

/// `key.json` in the cloud.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct KeyFile {
    pub version: u32,
    /// [`Keys::id`].
    pub id: String,
    pub state: KeyState,
    /// Proves that `state` was written by someone who has the key.
    pub state_mac: String,
    /// The master key, in the age format.
    pub key: String,
}

impl KeyFile {
    pub fn new(keys: &Keys, password: &str) -> Result<KeyFile, String> {
        Ok(KeyFile {
            version: 1,
            id: keys.id.clone(),
            state: KeyState::TurningOn,
            state_mac: keys.state_mac(KeyState::TurningOn),
            key: keys.lock(password)?,
        })
    }

    pub fn parse(bytes: &[u8]) -> Result<KeyFile, SyncError> {
        let fail = |summary: &str| SyncError::Api {
            status: 422,
            summary: summary.into(),
        };
        #[derive(Deserialize)]
        struct Version {
            version: u32,
        }
        match serde_json::from_slice::<Version>(bytes) {
            Ok(v) if v.version > 1 => Err(fail(
                "a newer version of NotepadEX encrypted the files: update this one",
            )),
            _ => serde_json::from_slice(bytes)
                .map_err(|_| fail("the file with the encryption key is damaged")),
        }
    }

    pub fn to_bytes(&self) -> Vec<u8> {
        serde_json::to_vec_pretty(self).unwrap_or_default()
    }

    pub fn with_state(&self, keys: &Keys, state: KeyState) -> KeyFile {
        KeyFile {
            state,
            state_mac: keys.state_mac(state),
            ..self.clone()
        }
    }

    pub fn with_password(&self, keys: &Keys, password: &str) -> Result<KeyFile, String> {
        Ok(KeyFile {
            key: keys.lock(password)?,
            ..self.clone()
        })
    }

    /// Whether `keys` are the ones of this file, and wrote its state.
    pub fn is_of(&self, keys: &Keys) -> bool {
        let Ok(claimed) = STANDARD.decode(&self.state_mac) else {
            return false;
        };
        self.id == keys.id
            && mac(&keys.state_mac, &[self.state.name().as_bytes()])
                .verify_slice(&claimed)
                .is_ok()
    }

    pub fn unlock(&self, password: &str) -> Result<Keys, String> {
        let text = nex_core::age::decrypt(self.key.as_bytes(), password).map_err(|e| match e {
            nex_core::age::Error::WrongPassword => e.to_string(),
            _ => format!("The encryption key in the cloud cannot be read. {e}"),
        })?;
        Keys::from_text(Wiped(text).as_str())
            .filter(|keys| self.is_of(keys))
            .ok_or_else(|| "The encryption key in the cloud is damaged.".to_owned())
    }
}
