//! The master password: keys of this computer ([`crate::seal`]) in a file
//! that only a password opens.
//!
//! The file is JSON. It names the keys by their ids, which are in every
//! sealed content anyway, and has the keys themselves in an age file
//! ([`crate::age`]), so that scrypt makes each guess at the password cost
//! about a second and 256 MiB. The password is only on the keys: a new one
//! needs no content to be sealed again.

use crate::age;
use crate::seal::{Key, KeyId};
use serde_json::{json, Value};

const VERSION: u64 = 1;

/// The keys, of which the first seals new content.
#[derive(Clone, PartialEq, Eq)]
pub struct Ring(pub Vec<(KeyId, Key)>);

/// The file, not opened yet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Locked {
    /// In the order of the [`Ring`]; never empty.
    pub ids: Vec<KeyId>,
    sealed: String,
}

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

pub fn from_hex<const N: usize>(text: &str) -> Option<[u8; N]> {
    let text = text.trim();
    if text.len() != 2 * N || !text.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let mut out = [0; N];
    for (i, b) in out.iter_mut().enumerate() {
        *b = u8::from_str_radix(&text[2 * i..2 * i + 2], 16).ok()?;
    }
    Some(out)
}

impl Ring {
    /// One line for each key: the id and the key. Also how a window hands
    /// its keys to the windows it opens.
    pub fn to_text(&self) -> String {
        let line = |(id, key): &(KeyId, Key)| format!("{} {}\n", hex(id), hex(key));
        self.0.iter().map(line).collect()
    }

    /// None when a line is something else, or there is none.
    pub fn parse(text: &str) -> Option<Ring> {
        let key = |line: &str| {
            let (id, key) = line.split_once(' ')?;
            Some((from_hex(id)?, from_hex(key)?))
        };
        let keys: Option<Vec<_>> = text.lines().map(key).collect();
        keys.filter(|k| !k.is_empty()).map(Ring)
    }

    /// The content of the file. Takes as long as the password protects.
    pub fn lock(&self, password: &str) -> Result<String, age::Error> {
        let sealed = age::encrypt(self.to_text().as_bytes(), password, true)?;
        let ids: Vec<String> = self.0.iter().map(|(id, _)| hex(id)).collect();
        let file = json!({
            "version": VERSION,
            "keys": ids,
            "sealed": String::from_utf8_lossy(&sealed),
        });
        Ok(format!("{file:#}\n"))
    }
}

impl Locked {
    /// None when it is damaged, or of a later version.
    pub fn parse(file: &str) -> Option<Locked> {
        let v: Value = serde_json::from_str(file).ok()?;
        if v["version"].as_u64()? != VERSION {
            return None;
        }
        let ids: Option<Vec<KeyId>> = (v["keys"].as_array()?.iter())
            .map(|id| from_hex(id.as_str()?))
            .collect();
        Some(Locked {
            ids: ids.filter(|ids| !ids.is_empty())?,
            sealed: v["sealed"].as_str()?.to_owned(),
        })
    }

    /// The key that new content is sealed with.
    pub fn current(&self) -> KeyId {
        self.ids[0]
    }

    pub fn open(&self, password: &str) -> Result<Ring, age::Error> {
        const DAMAGED: age::Error = age::Error::Damaged("the keys are not those it names");
        let text = age::decrypt(self.sealed.as_bytes(), password)?;
        let ring = std::str::from_utf8(&text).ok().and_then(Ring::parse);
        let ring = ring.ok_or(DAMAGED)?;
        let same = ring.0.iter().map(|(id, _)| id).eq(&self.ids);
        same.then_some(ring).ok_or(DAMAGED)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ring() -> Ring {
        Ring(vec![([1; 8], [2; 32]), ([0xab; 8], [4; 32])])
    }

    #[test]
    fn opens_with_its_password_only() {
        let file = ring().lock("correct horse").unwrap();
        assert!(!file.contains(&hex(&[2; 32])));
        let locked = Locked::parse(&file).unwrap();
        assert_eq!(locked.current(), [1; 8]);
        assert!(locked.open("correct horse") == Ok(ring()));
        assert!(locked.open("Correct horse") == Err(age::Error::WrongPassword));
        // another password on the same keys
        let again = Locked::parse(&ring().lock("new").unwrap()).unwrap();
        assert!(again.open("new") == Ok(ring()));
        assert!(again.open("correct horse").is_err());
    }

    #[test]
    fn a_changed_file_does_not_open() {
        let file = ring().lock("x").unwrap();
        let other = file.replacen(&hex(&[1; 8]), &hex(&[9; 8]), 1);
        assert!(Locked::parse(&other).unwrap().open("x").is_err());
        for bad in ["", "{}", &file[..file.len() / 2]] {
            assert_eq!(Locked::parse(bad), None);
        }
        let later = file.replacen("\"version\": 1", "\"version\": 2", 1);
        assert_ne!(later, file);
        assert_eq!(Locked::parse(&later), None);
    }

    #[test]
    fn hex_comes_back() {
        assert_eq!(from_hex(&hex(&[0, 9, 255])), Some([0, 9, 255]));
        assert_eq!(from_hex::<2>("00"), None);
        assert_eq!(from_hex::<1>("zz"), None);
        assert_eq!(from_hex::<1>("+1"), None);
        assert_eq!(from_hex::<1>("é"), None);
        assert!(Ring::parse("").is_none());
        assert!(Ring::parse("00 11").is_none());
    }
}
