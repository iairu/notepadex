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
use std::io::{self, BufRead, Read, Write};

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

/// Whether a file that begins with `head` may be encrypted.
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
pub(crate) fn looks_encrypted(head: &[u8]) -> bool {
    let trimmed = head.trim_ascii_start();
    // (what is not ASCII may be a space, too)
    head.starts_with(INTRO)
        || trimmed.starts_with(ARMOR_BEGIN.as_bytes())
        || trimmed.first().is_some_and(|b| !b.is_ascii()) && is_encrypted(head)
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
    Sealer::with(password, log_n)?.seal(plain, armor)
}

/// Encrypts many contents with one password, which is worked on only once.
/// Each result is an age file of its own.
///
/// The files share their file key, which is random. Every payload still has a
/// key of its own, as that comes from the file key and a new random nonce.
pub struct Sealer {
    /// Up to the nonce of the payload.
    header: Vec<u8>,
    file_key: [u8; 16],
}

impl Sealer {
    /// Takes about a second: see [`WORK_FACTOR`].
    pub fn new(password: &str) -> Result<Sealer, Error> {
        Sealer::with(password, WORK_FACTOR)
    }

    fn with(password: &str, log_n: u8) -> Result<Sealer, Error> {
        let (header, file_key) = new_header(password, log_n)?;
        Ok(Sealer { header, file_key })
    }

    pub fn seal(&self, plain: &[u8], armor: bool) -> Result<Vec<u8>, Error> {
        let (nonce, cipher) = new_payload(&self.file_key)?;
        seal_payload(&self.header, &nonce, &cipher, plain, armor)
    }

    /// What [`Sealer::from_secret`] makes the same one of, without the
    /// password. It opens every file of this sealer, so it has to be kept
    /// like a password, but does not tell the password.
    pub fn secret(&self) -> String {
        let mut bytes = self.file_key.to_vec();
        bytes.extend_from_slice(&self.header);
        let text = STANDARD.encode(&bytes);
        bytes.fill(0);
        text
    }

    /// None for a text that is not the [`Sealer::secret`] of one.
    pub fn from_secret(text: &str) -> Option<Sealer> {
        let bytes = STANDARD.decode(text.trim()).ok()?;
        let (key, header) = bytes.split_first_chunk::<16>()?;
        // its last line is the MAC, up to and including "---"
        let macced = header.len().checked_sub(MAC_LINE)?;
        let mac = header_mac(key, header.get(..macced)?).ok()?;
        let line = format!(" {}\n", STANDARD_NO_PAD.encode(mac));
        (header.starts_with(INTRO) && header[macced..] == *line.as_bytes()).then(|| Sealer {
            header: header.to_vec(),
            file_key: *key,
        })
    }
}

/// What comes after the "---" of a header: a space, 32 bytes as Base64, and
/// the end of the line.
const MAC_LINE: usize = 1 + 43 + 1;

impl Drop for Sealer {
    /// Overwrites the key, so it does not linger in freed memory.
    fn drop(&mut self) {
        for b in &mut self.file_key {
            // SAFETY: a valid reference to a byte
            unsafe { std::ptr::write_volatile(b, 0) };
        }
    }
}

fn seal_payload(
    header: &[u8],
    nonce: &[u8],
    cipher: &ChaCha20Poly1305,
    plain: &[u8],
    armor: bool,
) -> Result<Vec<u8>, Error> {
    let mut out = Vec::with_capacity(plain.len() + plain.len() / CHUNK * TAG + 256);
    out.extend_from_slice(header);
    out.extend_from_slice(nonce);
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

/// The nonce of a new payload, which comes before its first chunk, and what
/// encrypts the chunks.
fn new_payload(file_key: &[u8]) -> Result<([u8; 16], ChaCha20Poly1305), Error> {
    let mut nonce = [0u8; 16];
    getrandom::fill(&mut nonce).map_err(|_| Error::Random)?;
    Ok((nonce, payload_cipher(file_key, &nonce)?))
}

/// The header of a new file, and its file key.
fn new_header(password: &str, log_n: u8) -> Result<(Vec<u8>, [u8; 16]), Error> {
    let mut file_key = [0u8; 16];
    let mut salt = [0u8; 16];
    getrandom::fill(&mut file_key).map_err(|_| Error::Random)?;
    getrandom::fill(&mut salt).map_err(|_| Error::Random)?;

    let wrap_key = scrypt_key(password, &salt, log_n)?;
    let wrapped = ChaCha20Poly1305::new_from_slice(&wrap_key)
        .map_err(|_| Error::Damaged("key"))?
        .encrypt(&[0u8; 12].into(), &file_key[..])
        .map_err(|_| Error::Damaged("wrap"))?;

    let mut out = Vec::with_capacity(256);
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
    Ok((out, file_key))
}

/// Decrypts an age file encrypted with a password.
pub fn decrypt(file: &[u8], password: &str) -> Result<Vec<u8>, Error> {
    decrypt_with(file, password, &mut None)
}

/// The same for many files. Those of one [`Sealer`] take no longer than a
/// single one, as the password is worked on only once.
pub fn decrypt_all(files: &[Vec<u8>], password: &str) -> Result<Vec<Vec<u8>>, Error> {
    let mut opened = None;
    let files = files.iter();
    files
        .map(|f| decrypt_with(f, password, &mut opened))
        .collect()
}

/// `opened`: the header of the file before and its key.
fn decrypt_with(
    file: &[u8],
    password: &str,
    opened: &mut Option<(Vec<u8>, Vec<u8>)>,
) -> Result<Vec<u8>, Error> {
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
    let (pos, file_key) = match opened {
        Some((header, key)) if file.starts_with(header) => (header.len(), key.clone()),
        _ => {
            let (pos, key) = open_header(file, password)?;
            *opened = Some((file[..pos].to_vec(), key.clone()));
            (pos, key)
        }
    };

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

/// Where the payload of a file begins, and its key.
fn open_header(file: &[u8], password: &str) -> Result<(usize, Vec<u8>), Error> {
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
    Ok((pos, file_key))
}

// ----- files too large for the memory ---------------------------------------

/// Encrypts what is written to it, in the binary form. Without
/// [`Writer::finish`] the file has no end, and does not open.
pub struct Writer<W: Write> {
    out: W,
    cipher: ChaCha20Poly1305,
    /// The chunk being filled: whether it is the last one is only known
    /// when more comes, or the end.
    chunk: Vec<u8>,
    count: u64,
}

impl<W: Write> Writer<W> {
    pub fn new(out: W, password: &str) -> io::Result<Writer<W>> {
        Writer::of(out, &Sealer::new(password)?)
    }

    /// The same without the password, and without its work.
    pub fn of(mut out: W, sealer: &Sealer) -> io::Result<Writer<W>> {
        let (nonce, cipher) = new_payload(&sealer.file_key)?;
        out.write_all(&sealer.header)?;
        out.write_all(&nonce)?;
        Ok(Writer {
            out,
            cipher,
            chunk: Vec::with_capacity(CHUNK),
            count: 0,
        })
    }

    fn put(&mut self, last: bool) -> io::Result<()> {
        let sealed = self
            .cipher
            .encrypt(&chunk_nonce(self.count, last).into(), &self.chunk[..])
            .map_err(|_| Error::Damaged("payload"))?;
        self.count += 1;
        self.chunk.clear();
        self.out.write_all(&sealed)
    }

    /// Writes the end, and gives back what was written to.
    pub fn finish(mut self) -> io::Result<W> {
        self.put(true)?;
        self.out.flush()?;
        Ok(self.out)
    }
}

impl<W: Write> Write for Writer<W> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if bytes.is_empty() {
            return Ok(0);
        }
        if self.chunk.len() == CHUNK {
            self.put(false)?;
        }
        let n = bytes.len().min(CHUNK - self.chunk.len());
        self.chunk.extend_from_slice(&bytes[..n]);
        Ok(n)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.out.flush()
    }
}

/// Decrypts a binary age file while it is read. A file that was cut short or
/// changed gives an error, not an early end.
pub struct Reader<R: BufRead> {
    file: R,
    cipher: ChaCha20Poly1305,
    plain: Vec<u8>,
    /// How much of `plain` was read.
    at: usize,
    count: u64,
    ended: bool,
}

/// More than the header of any file with a password.
const MAX_HEADER: usize = 4096;

impl<R: BufRead> Reader<R> {
    pub fn new(mut file: R, password: &str) -> io::Result<Reader<R>> {
        let mut header = Vec::new();
        loop {
            let line = header.len();
            let left = (MAX_HEADER - line) as u64;
            (&mut file).take(left).read_until(b'\n', &mut header)?;
            if line == 0 && header != INTRO {
                return Err(Error::Damaged("not an age file").into());
            }
            if header.len() == line || !header.ends_with(b"\n") {
                return Err(Error::Damaged("header ends early").into());
            }
            if header[line..].starts_with(b"---") {
                break;
            }
        }
        let (_, file_key) = open_header(&header, password)?;
        Reader::payload(file, &file_key)
    }

    /// Reads a file of `sealer` without the password.
    pub fn of(mut file: R, sealer: &Sealer) -> io::Result<Reader<R>> {
        let mut header = vec![0; sealer.header.len()];
        file.read_exact(&mut header)?;
        if header != sealer.header {
            return Err(Error::WrongPassword.into());
        }
        Reader::payload(file, &sealer.file_key)
    }

    fn payload(mut file: R, file_key: &[u8]) -> io::Result<Reader<R>> {
        let mut nonce = [0; 16];
        file.read_exact(&mut nonce)
            .map_err(|_| Error::Damaged("payload too short"))?;
        Ok(Reader {
            file,
            cipher: payload_cipher(file_key, &nonce)?,
            plain: Vec::new(),
            at: 0,
            count: 0,
            ended: false,
        })
    }

    fn next_chunk(&mut self) -> io::Result<()> {
        let mut sealed = Vec::with_capacity(CHUNK + TAG);
        (&mut self.file)
            .take((CHUNK + TAG) as u64)
            .read_to_end(&mut sealed)?;
        let last = self.file.fill_buf()?.is_empty();
        if sealed.len() < TAG || (last && sealed.len() == TAG && self.count > 0) {
            return Err(Error::Damaged("payload chunk").into());
        }
        self.plain = self
            .cipher
            .decrypt(&chunk_nonce(self.count, last).into(), &sealed[..])
            .map_err(|_| Error::Damaged("payload does not decrypt"))?;
        self.at = 0;
        self.count += 1;
        self.ended = last;
        Ok(())
    }
}

impl<R: BufRead> Read for Reader<R> {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        while self.at == self.plain.len() && !self.ended {
            self.next_chunk()?;
        }
        let n = out.len().min(self.plain.len() - self.at);
        out[..n].copy_from_slice(&self.plain[self.at..self.at + n]);
        self.at += n;
        Ok(n)
    }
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
    // (asked of every file a search reads: most are told by one byte; what
    // is not ASCII may be a space to `trim`)
    let first = bytes.iter().find(|b| !matches!(b, b'\t'..=b'\r' | b' '))?;
    if first.is_ascii() && *first != b'-' {
        return None;
    }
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
    fn a_sealer_makes_many_files() {
        let sealer = Sealer::with("p", N).unwrap();
        let files: Vec<Vec<u8>> = (["one", "one", "two"].iter())
            .map(|t| sealer.seal(t.as_bytes(), true).unwrap())
            .collect();
        assert_ne!(files[0], files[1]);
        for (file, text) in files.iter().zip(["one", "one", "two"]) {
            assert!(is_armored(file));
            assert_eq!(decrypt(file, "p").unwrap(), text.as_bytes());
            assert_eq!(decrypt(file, "q"), Err(Error::WrongPassword));
        }
        let all = [
            &files[..],
            &[encrypt_with(b"other", "p", false, N).unwrap()],
        ]
        .concat();
        let plain = decrypt_all(&all, "p").unwrap();
        assert_eq!(plain, [&b"one"[..], b"one", b"two", b"other"]);
        assert_eq!(decrypt_all(&all, "q"), Err(Error::WrongPassword));
        // the payloads have different keys
        let raw = |f: &[u8]| STANDARD.decode(armored_body(f).unwrap()).unwrap();
        let (a, b) = (raw(&files[0]), raw(&files[1]));
        let at = sealer.header.len();
        assert_eq!(a[..at], b[..at]);
        assert_ne!(a[at..at + 16], b[at..at + 16]);
        assert_ne!(a[at + 16..], b[at + 16..]);
    }

    #[test]
    fn a_kept_sealer_needs_no_password() {
        let sealer = Sealer::with("p", N).unwrap();
        let secret = sealer.secret();
        let again = Sealer::from_secret(&secret).unwrap();
        let mut w = Writer::of(Vec::new(), &again).unwrap();
        w.write_all(b"text").unwrap();
        let file = w.finish().unwrap();
        // the password still opens the file, and so does what was kept
        assert_eq!(decrypt(&file, "p").unwrap(), b"text");
        assert_eq!(decrypt(&file, "q"), Err(Error::WrongPassword));
        let mut text = String::new();
        let mut r = Reader::of(&file[..], &sealer).unwrap();
        r.read_to_string(&mut text).unwrap();
        assert_eq!(text, "text");
        let other = Sealer::with("p", N).unwrap();
        assert!(Reader::of(&file[..], &other).is_err());
        // one that was damaged would write files that nothing opens
        let bytes = STANDARD.decode(&secret).unwrap();
        for i in [0, 15, 16, 60, bytes.len() - 2] {
            let mut bad = bytes.clone();
            bad[i] ^= 1;
            assert!(Sealer::from_secret(&STANDARD.encode(bad)).is_none(), "{i}");
        }
        for bad in ["", "AAAA", "no base64", &STANDARD.encode(&bytes[..40])] {
            assert!(Sealer::from_secret(bad).is_none(), "{bad}");
        }
    }

    #[test]
    fn streams_are_the_same_files() {
        for len in [0, 1, CHUNK - 1, CHUNK, CHUNK + 1, 2 * CHUNK, 2 * CHUNK + 7] {
            let plain: Vec<u8> = (0..len).map(|i| (i * 31 % 251) as u8).collect();
            let mut w = Writer::new(Vec::new(), "p").unwrap();
            // in pieces that do not fit the chunks
            for piece in plain.chunks(1000) {
                w.write_all(piece).unwrap();
            }
            let file = w.finish().unwrap();
            assert_eq!(decrypt(&file, "p").unwrap(), plain, "len {len}");
            let read = |file: &[u8], password: &str| {
                let mut out = Vec::new();
                Reader::new(file, password)?.read_to_end(&mut out)?;
                io::Result::Ok(out)
            };
            assert_eq!(read(&file, "p").unwrap(), plain, "len {len}");
            assert!(read(&file, "q").is_err());
            for cut in [10, file.len() / 2, file.len() - 1] {
                assert!(read(&file[..cut], "p").is_err(), "{len} cut to {cut}");
            }
            // a whole chunk is missing at the end
            if len > CHUNK {
                let tail = (len - 1) % CHUNK + 1 + TAG;
                assert!(read(&file[..file.len() - tail], "p").is_err());
            }
        }
        assert!(Reader::new(&b"hello\n"[..], "p").is_err());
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
        let pass = age::secrecy::SecretString::from("FAKE SECRET".to_owned());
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
            assert_eq!(decrypt(&out, "FAKE SECRET").unwrap(), plain);
        }
    }

    #[test]
    fn age_opens_our_files() {
        for armor in [false, true] {
            let plain = vec![b'y'; CHUNK + 9];
            let file = encrypt_with(&plain, "FAKE SECRET", armor, N).unwrap();
            let identity = age::scrypt::Identity::new(age::secrecy::SecretString::from(
                "FAKE SECRET".to_owned(),
            ));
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
