//! Password-protected files in the age format (age-encryption.org/v1),
//! with a passphrase: one `scrypt` recipient stanza, the header MAC and the
//! ChaCha20-Poly1305 STREAM payload, as in the specification at
//! <https://age-encryption.org/v1>. Files written here open in `age -d` and
//! `rage -d`, and files they encrypt with `-p` open here, binary or ASCII
//! armored (`-a`).
//!
//! Only passphrase files are read: files encrypted to X25519, SSH or plugin
//! recipients have no password to ask for.

use base64::engine::general_purpose::{STANDARD, STANDARD_NO_PAD};
use base64::Engine;
use chacha20poly1305::aead::{Aead, KeyInit};
use chacha20poly1305::ChaCha20Poly1305;
use hkdf::Hkdf;
use hmac::{Hmac, Mac};
use sha2::Sha256;
use std::fmt;

const INTRO: &[u8] = b"age-encryption.org/v1\n";
const SCRYPT_LABEL: &[u8] = b"age-encryption.org/v1/scrypt";
const ARMOR_BEGIN: &str = "-----BEGIN AGE ENCRYPTED FILE-----";
const ARMOR_END: &str = "-----END AGE ENCRYPTED FILE-----";
/// Plain text per STREAM chunk.
const CHUNK: usize = 64 * 1024;
const TAG: usize = 16;
/// The scrypt work factor of new files (2^18, as age and rage use: about
/// a second and 256 MiB). The web app uses less memory, for phones.
#[cfg(all(not(target_arch = "wasm32"), not(test)))]
pub const WORK_FACTOR: u8 = 18;
#[cfg(all(target_arch = "wasm32", not(test)))]
pub const WORK_FACTOR: u8 = 16;
#[cfg(test)]
pub const WORK_FACTOR: u8 = 10;
/// Files that ask for more work than this are refused (age's own limit).
pub const MAX_WORK_FACTOR: u8 = 22;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    /// The password is not the one the file was encrypted with.
    WrongPassword,
    /// An age file for keys, not for a password.
    NotPassword,
    /// The file asks for more scrypt work than [`MAX_WORK_FACTOR`].
    TooMuchWork(u8),
    /// Not a valid age file, or changed since it was written.
    Damaged(&'static str),
    /// No random numbers from the system.
    Random,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::WrongPassword => write!(f, "The password is incorrect."),
            Error::NotPassword => write!(
                f,
                "This file is encrypted with age keys, not with a password."
            ),
            Error::TooMuchWork(n) => write!(
                f,
                "This file asks for too much work to unlock (scrypt work factor {n}, at most {MAX_WORK_FACTOR})."
            ),
            Error::Damaged(why) => write!(f, "The encrypted file is damaged: {why}."),
            Error::Random => write!(f, "The system gave no random numbers to encrypt with."),
        }
    }
}

impl std::error::Error for Error {}

impl From<Error> for std::io::Error {
    fn from(e: Error) -> Self {
        let kind = match e {
            Error::Random => std::io::ErrorKind::Other,
            _ => std::io::ErrorKind::InvalidData,
        };
        std::io::Error::new(kind, e)
    }
}

/// True when `bytes` are an age file, binary or armored.
pub fn is_encrypted(bytes: &[u8]) -> bool {
    bytes.starts_with(INTRO) || armored_body(bytes).is_some()
}

/// True when `bytes` are an ASCII-armored age file.
pub fn is_armored(bytes: &[u8]) -> bool {
    armored_body(bytes).is_some()
}

/// Encrypts `plain` with `password` at the work factor `log_n`; `armor`
/// writes the ASCII-armored form (`age -a`).
pub fn encrypt(plain: &[u8], password: &str, armor: bool) -> Result<Vec<u8>, Error> {
    encrypt_with(plain, password, armor, WORK_FACTOR)
}

pub fn encrypt_with(
    plain: &[u8],
    password: &str,
    armor: bool,
    log_n: u8,
) -> Result<Vec<u8>, Error> {
    let mut file_key = [0u8; 16];
    let mut salt = [0u8; 16];
    let mut nonce = [0u8; 16];
    getrandom::fill(&mut file_key).map_err(|_| Error::Random)?;
    getrandom::fill(&mut salt).map_err(|_| Error::Random)?;
    getrandom::fill(&mut nonce).map_err(|_| Error::Random)?;

    let wrap_key = scrypt_key(password, &salt, log_n)?;
    let wrapped = ChaCha20Poly1305::new_from_slice(&wrap_key)
        .map_err(|_| Error::Damaged("key"))?
        .encrypt(&[0u8; 12].into(), &file_key[..])
        .map_err(|_| Error::Damaged("wrap"))?;

    let mut out = Vec::with_capacity(plain.len() + plain.len() / CHUNK * TAG + 256);
    out.extend_from_slice(INTRO);
    out.extend_from_slice(b"-> scrypt ");
    out.extend_from_slice(STANDARD_NO_PAD.encode(salt).as_bytes());
    out.extend_from_slice(format!(" {log_n}\n").as_bytes());
    // 32 bytes: 43 characters, one line shorter than 64
    out.extend_from_slice(STANDARD_NO_PAD.encode(&wrapped).as_bytes());
    out.extend_from_slice(b"\n---");
    let mac = header_mac(&file_key, &out)?;
    out.push(b' ');
    out.extend_from_slice(STANDARD_NO_PAD.encode(mac).as_bytes());
    out.push(b'\n');

    out.extend_from_slice(&nonce);
    let cipher = payload_cipher(&file_key, &nonce)?;
    let count = plain.len().div_ceil(CHUNK).max(1);
    for i in 0..count {
        let chunk = &plain[(i * CHUNK).min(plain.len())..((i + 1) * CHUNK).min(plain.len())];
        let sealed = cipher
            .encrypt(&chunk_nonce(i as u64, i + 1 == count).into(), chunk)
            .map_err(|_| Error::Damaged("payload"))?;
        out.extend_from_slice(&sealed);
    }

    if armor {
        let mut text = String::with_capacity(out.len() * 4 / 3 + 128);
        text.push_str(ARMOR_BEGIN);
        text.push('\n');
        let b64 = STANDARD.encode(&out);
        for line in b64.as_bytes().chunks(64) {
            text.push_str(std::str::from_utf8(line).unwrap_or_default());
            text.push('\n');
        }
        text.push_str(ARMOR_END);
        text.push('\n');
        return Ok(text.into_bytes());
    }
    Ok(out)
}

/// Decrypts an age file encrypted with a password.
pub fn decrypt(file: &[u8], password: &str) -> Result<Vec<u8>, Error> {
    let dearmored;
    let file = match armored_body(file) {
        Some(body) => {
            dearmored = STANDARD
                .decode(body)
                .map_err(|_| Error::Damaged("bad armor"))?;
            &dearmored[..]
        }
        None => file,
    };
    let rest = file
        .strip_prefix(INTRO)
        .ok_or(Error::Damaged("not an age file"))?;

    // the stanzas, up to the MAC line
    let mut pos = INTRO.len();
    let mut stanzas: Vec<(Vec<String>, Vec<u8>)> = Vec::new();
    let mut lines = LineReader { data: rest, pos: 0 };
    let mac_line = loop {
        let line = lines.next().ok_or(Error::Damaged("header ends early"))?;
        if let Some(args) = line.strip_prefix("-> ") {
            let args: Vec<String> = args.split(' ').map(str::to_owned).collect();
            let mut body = String::new();
            loop {
                let l = lines.next().ok_or(Error::Damaged("header ends early"))?;
                if l.len() > 64 {
                    return Err(Error::Damaged("stanza line too long"));
                }
                body.push_str(l);
                if l.len() < 64 {
                    break;
                }
            }
            let body = STANDARD_NO_PAD
                .decode(&body)
                .map_err(|_| Error::Damaged("stanza body"))?;
            stanzas.push((args, body));
        } else if line == "---" || line.starts_with("--- ") {
            break line;
        } else {
            return Err(Error::Damaged("unexpected header line"));
        }
    };
    // the header as MACed: everything up to and including "---"
    let header_len = pos + lines.pos - mac_line.len() - 1 + 3;
    pos += lines.pos;
    let mac = mac_line
        .strip_prefix("--- ")
        .and_then(|m| STANDARD_NO_PAD.decode(m).ok())
        .filter(|m| m.len() == 32)
        .ok_or(Error::Damaged("header MAC"))?;

    let scrypt: Vec<_> = stanzas
        .iter()
        .filter(|(args, _)| args.first().map(String::as_str) == Some("scrypt"))
        .collect();
    if scrypt.is_empty() {
        return Err(Error::NotPassword);
    }
    if scrypt.len() != 1 || stanzas.len() != 1 {
        // a scrypt stanza must be the only one
        return Err(Error::Damaged("scrypt stanza not alone"));
    }
    let (args, body) = scrypt[0];
    if args.len() != 3 || body.len() != 32 {
        return Err(Error::Damaged("scrypt stanza"));
    }
    let salt = STANDARD_NO_PAD
        .decode(&args[1])
        .ok()
        .filter(|s| s.len() == 16)
        .ok_or(Error::Damaged("scrypt salt"))?;
    let log_n: u8 = args[2]
        .parse()
        .ok()
        .filter(|n| *n > 0 && !args[2].starts_with('0'))
        .ok_or(Error::Damaged("scrypt work factor"))?;
    if log_n > MAX_WORK_FACTOR {
        return Err(Error::TooMuchWork(log_n));
    }
    let wrap_key = scrypt_key(password, &salt, log_n)?;
    let file_key = ChaCha20Poly1305::new_from_slice(&wrap_key)
        .map_err(|_| Error::Damaged("key"))?
        .decrypt(&[0u8; 12].into(), &body[..])
        .map_err(|_| Error::WrongPassword)?;

    // the header MAC
    let mut m = <Hmac<Sha256> as KeyInit>::new_from_slice(&hmac_key(&file_key)?)
        .map_err(|_| Error::Damaged("key"))?;
    m.update(&file[..header_len]);
    m.verify_slice(&mac)
        .map_err(|_| Error::Damaged("header MAC does not match"))?;

    // the payload
    let payload = &file[pos..];
    if payload.len() < 16 + TAG {
        return Err(Error::Damaged("payload too short"));
    }
    let (nonce, mut sealed) = payload.split_at(16);
    let cipher = payload_cipher(&file_key, nonce)?;
    let mut plain = Vec::with_capacity(sealed.len());
    let mut i = 0u64;
    loop {
        let n = sealed.len().min(CHUNK + TAG);
        let last = n == sealed.len();
        if n < TAG || (last && n == TAG && i > 0) {
            return Err(Error::Damaged("payload chunk"));
        }
        let chunk = cipher
            .decrypt(&chunk_nonce(i, last).into(), &sealed[..n])
            .map_err(|_| Error::Damaged("payload does not decrypt"))?;
        plain.extend_from_slice(&chunk);
        sealed = &sealed[n..];
        if last {
            break;
        }
        i += 1;
    }
    Ok(plain)
}

fn scrypt_key(password: &str, salt: &[u8], log_n: u8) -> Result<[u8; 32], Error> {
    let mut full_salt = Vec::with_capacity(SCRYPT_LABEL.len() + salt.len());
    full_salt.extend_from_slice(SCRYPT_LABEL);
    full_salt.extend_from_slice(salt);
    let params = scrypt::Params::new(log_n, 8, 1).map_err(|_| Error::Damaged("scrypt"))?;
    let mut key = [0u8; 32];
    scrypt::scrypt(password.as_bytes(), &full_salt, &params, &mut key)
        .map_err(|_| Error::Damaged("scrypt"))?;
    Ok(key)
}

fn hkdf(salt: &[u8], ikm: &[u8], info: &[u8]) -> Result<[u8; 32], Error> {
    let mut out = [0u8; 32];
    Hkdf::<Sha256>::new(Some(salt), ikm)
        .expand(info, &mut out)
        .map_err(|_| Error::Damaged("hkdf"))?;
    Ok(out)
}

fn hmac_key(file_key: &[u8]) -> Result<[u8; 32], Error> {
    hkdf(&[], file_key, b"header")
}

fn header_mac(file_key: &[u8], header: &[u8]) -> Result<[u8; 32], Error> {
    let mut m = <Hmac<Sha256> as KeyInit>::new_from_slice(&hmac_key(file_key)?)
        .map_err(|_| Error::Damaged("key"))?;
    m.update(header);
    Ok(m.finalize().into_bytes().into())
}

fn payload_cipher(file_key: &[u8], nonce: &[u8]) -> Result<ChaCha20Poly1305, Error> {
    let key = hkdf(nonce, file_key, b"payload")?;
    ChaCha20Poly1305::new_from_slice(&key).map_err(|_| Error::Damaged("key"))
}

/// STREAM nonce: an 11-byte big-endian chunk counter and the last-chunk
/// flag.
fn chunk_nonce(counter: u64, last: bool) -> [u8; 12] {
    let mut n = [0u8; 12];
    n[3..11].copy_from_slice(&counter.to_be_bytes());
    n[11] = last as u8;
    n
}

/// The Base64 between the armor lines, without line breaks.
fn armored_body(bytes: &[u8]) -> Option<String> {
    let text = std::str::from_utf8(bytes).ok()?.trim();
    let inner = text.strip_prefix(ARMOR_BEGIN)?.strip_suffix(ARMOR_END)?;
    Some(inner.split_whitespace().collect())
}

/// Header lines, each ending in `\n` (not included).
struct LineReader<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> LineReader<'a> {
    fn next(&mut self) -> Option<&'a str> {
        let rest = &self.data[self.pos..];
        let end = rest.iter().position(|&b| b == b'\n')?;
        let line = std::str::from_utf8(&rest[..end]).ok()?;
        self.pos += end + 1;
        Some(line)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};

    // a small work factor keeps the tests quick
    const N: u8 = 10;

    #[test]
    fn round_trip_sizes() {
        for len in [
            0,
            1,
            100,
            CHUNK - 1,
            CHUNK,
            CHUNK + 1,
            3 * CHUNK,
            3 * CHUNK + 7,
        ] {
            let plain: Vec<u8> = (0..len).map(|i| (i * 31 % 251) as u8).collect();
            for armor in [false, true] {
                let file = encrypt_with(&plain, "pässwörd", armor, N).unwrap();
                assert!(is_encrypted(&file));
                assert_eq!(is_armored(&file), armor);
                assert_eq!(decrypt(&file, "pässwörd").unwrap(), plain, "len {len}");
            }
        }
    }

    #[test]
    fn wrong_password_and_tampering() {
        let file = encrypt_with(b"secret notes", "right", false, N).unwrap();
        assert_eq!(decrypt(&file, "wrong"), Err(Error::WrongPassword));
        let mut bad = file.clone();
        let last = bad.len() - 1;
        bad[last] ^= 1;
        assert!(matches!(decrypt(&bad, "right"), Err(Error::Damaged(_))));
        // no plain text in the file
        assert!(!file.windows(6).any(|w| w == b"secret"));
        assert!(!is_encrypted(b"hello"));
    }

    #[test]
    fn opens_files_of_age() {
        let pass = age::secrecy::SecretString::from("hunter2".to_owned());
        let plain = vec![b'x'; CHUNK * 2 + 5];
        for armor in [false, true] {
            let mut recipient = age::scrypt::Recipient::new(pass.clone());
            recipient.set_work_factor(N);
            let encryptor =
                age::Encryptor::with_recipients(std::iter::once(&recipient as _)).unwrap();
            let mut out = Vec::new();
            if armor {
                let armored = age::armor::ArmoredWriter::wrap_output(
                    &mut out,
                    age::armor::Format::AsciiArmor,
                )
                .unwrap();
                let mut w = encryptor.wrap_output(armored).unwrap();
                w.write_all(&plain).unwrap();
                w.finish().unwrap().finish().unwrap();
            } else {
                let mut w = encryptor.wrap_output(&mut out).unwrap();
                w.write_all(&plain).unwrap();
                w.finish().unwrap();
            }
            assert_eq!(decrypt(&out, "hunter2").unwrap(), plain);
        }
    }

    #[test]
    fn age_opens_our_files() {
        for armor in [false, true] {
            let plain = vec![b'y'; CHUNK + 9];
            let file = encrypt_with(&plain, "hunter2", armor, N).unwrap();
            let identity =
                age::scrypt::Identity::new(age::secrecy::SecretString::from("hunter2".to_owned()));
            let reader = age::armor::ArmoredReader::new(&file[..]);
            let decryptor = age::Decryptor::new(reader).unwrap();
            let mut r = decryptor
                .decrypt(std::iter::once(&identity as &dyn age::Identity))
                .unwrap();
            let mut got = Vec::new();
            r.read_to_end(&mut got).unwrap();
            assert_eq!(got, plain);
        }
    }
}
