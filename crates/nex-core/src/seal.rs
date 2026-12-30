//! Content sealed with a key of this computer: what NotepadEX keeps for
//! itself on the disk (unsaved text, the keys of channels) and other
//! programs should not read there.
//!
//! A sealed content is [`MAGIC`], the id of its key, a random nonce of 24
//! bytes, and the XChaCha20-Poly1305 of the content, which covers the magic
//! and the id too. The id tells which key opens it, so that content sealed
//! with an earlier key is never taken for damaged.

use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::XChaCha20Poly1305;

/// What a sealed content begins with; the id of its key comes next.
pub const MAGIC: &[u8; 8] = b"NEXSEAL1";
const NONCE: usize = 24;
/// The magic and the id of the key.
pub const HEAD: usize = MAGIC.len() + 8;

pub type KeyId = [u8; 8];
pub use crate::secret::Key;

/// Seals `content`; none when the system has no random numbers.
pub fn seal(id: &KeyId, key: &Key, content: &[u8]) -> Option<Vec<u8>> {
    let mut nonce = [0u8; NONCE];
    getrandom::fill(&mut nonce).ok()?;
    let mut out = Vec::with_capacity(HEAD + NONCE + content.len() + 16);
    out.extend(MAGIC);
    out.extend(id);
    let sealed = XChaCha20Poly1305::new_from_slice(&**key)
        .ok()?
        .encrypt(
            &nonce.into(),
            Payload {
                msg: content,
                aad: &out,
            },
        )
        .ok()?;
    out.extend(nonce);
    out.extend(sealed);
    Some(out)
}

/// The id of the key that opens `sealed`, of which only the first [`HEAD`]
/// bytes are looked at; none when it is not sealed.
pub fn key_id(sealed: &[u8]) -> Option<KeyId> {
    sealed.strip_prefix(MAGIC)?.get(..8)?.try_into().ok()
}

/// The content; none when it is damaged or `key` is another one.
pub fn open(key: &Key, sealed: &[u8]) -> Option<Vec<u8>> {
    key_id(sealed)?;
    let (head, rest) = sealed.split_at_checked(HEAD)?;
    let (nonce, content) = rest.split_at_checked(NONCE)?;
    let nonce: [u8; NONCE] = nonce.try_into().ok()?;
    XChaCha20Poly1305::new_from_slice(&**key)
        .ok()?
        .decrypt(
            &nonce.into(),
            Payload {
                msg: content,
                aad: head,
            },
        )
        .ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(byte: u8) -> Key {
        Key::take(&mut [byte; 32])
    }

    #[test]
    fn opens_with_its_key_only() {
        let sealed = seal(&[1; 8], &key(2), b"unsaved").unwrap();
        assert!(!sealed.windows(7).any(|w| w == b"unsaved"));
        assert_eq!(key_id(&sealed[..HEAD]), Some([1; 8]));
        assert_eq!(open(&key(2), &sealed).as_deref(), Some(&b"unsaved"[..]));
        assert_eq!(open(&key(3), &sealed), None);
        for i in 0..sealed.len() {
            let mut damaged = sealed.clone();
            damaged[i] ^= 1;
            assert_eq!(open(&key(2), &damaged), None, "{i}");
            assert_eq!(open(&key(2), &sealed[..i]), None, "{i}");
        }
        assert_eq!(key_id(b"plain text"), None);
    }
}
