//! Is a release really from NotepadEX's developer? Its files and their
//! checksums both come from GitHub, so whoever took over the account there
//! could change both. The signature is made on the developer's own computer,
//! with a key that GitHub never sees (docs/RELEASING.md, "Signing updates").
//!
//! What is signed is the `.sha256` file of each package, a line as
//! `sha256sum` writes it. It names the package, and with it the version: an
//! old package cannot be passed off as a new version. The signature is a
//! minisign one (Ed25519), in `<package>.sha256.minisig`.

use minisign_verify::{PublicKey, Signature};

/// The ending of a checksum file's signature.
pub const ENDING: &str = ".minisig";

/// The lines of keys.txt or recovery.txt that are keys.
pub fn lines(text: &str) -> Vec<String> {
    text.lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .map(str::to_string)
        .collect()
}

pub fn is_key(key: &str) -> bool {
    PublicKey::from_base64(key).is_ok()
}

/// Whether updates have to be signed: once there is a key. The interface
/// tests install packages of their own.
pub fn required() -> bool {
    !cfg!(test) && !lines(include_str!("keys.txt")).is_empty()
}

/// Whether `signature` was made for `text` with one of `keys`.
pub fn signed_by(keys: &[String], text: &str, signature: &str) -> Result<(), String> {
    let signature = Signature::decode(signature).map_err(|e| e.to_string())?;
    let good = keys
        .iter()
        .filter_map(|k| PublicKey::from_base64(k).ok())
        .any(|k| k.verify(text.as_bytes(), &signature, false).is_ok());
    good.then_some(())
        .ok_or("its signature is not one of NotepadEX's".into())
}

/// The SHA-256 that `sums` has for the package `name`, when `signature` was
/// made with one of `keys` ([`super::trust`]).
pub fn checked(keys: &[String], name: &str, sums: &str, signature: &str) -> Result<String, String> {
    signed_by(keys, sums, signature)?;
    let (sha256, file) = sums.trim_end().split_once(' ').unwrap_or_default();
    // "*" before the name: written on Windows
    let file = file.trim_start_matches([' ', '*']);
    if file != name || sha256.len() != 64 || !sha256.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err("its signature is for another file".into());
    }
    Ok(sha256.to_ascii_lowercase())
}

/// A key that cannot be read would stop every update.
#[test]
fn the_keys_can_be_read() {
    let first = [include_str!("keys.txt"), include_str!("recovery.txt")];
    for key in first.into_iter().flat_map(lines) {
        assert!(is_key(&key), "{key}");
    }
}
