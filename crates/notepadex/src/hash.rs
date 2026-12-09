//! MD5 and SHA digests for the Tools menu.

use md5::Digest as _;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Md5,
    Sha1,
    Sha256,
    Sha512,
}

impl Kind {
    #[allow(dead_code)]
    pub fn name(self) -> &'static str {
        match self {
            Kind::Md5 => "MD5",
            Kind::Sha1 => "SHA-1",
            Kind::Sha256 => "SHA-256",
            Kind::Sha512 => "SHA-512",
        }
    }
}

fn to_hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// The digest of `bytes` in lowercase hexadecimal, as Notepad++ shows it.
pub fn hex(kind: Kind, bytes: &[u8]) -> String {
    match kind {
        Kind::Md5 => to_hex(&md5::Md5::digest(bytes)),
        Kind::Sha1 => to_hex(&sha1::Sha1::digest(bytes)),
        Kind::Sha256 => to_hex(&sha2::Sha256::digest(bytes)),
        Kind::Sha512 => to_hex(&sha2::Sha512::digest(bytes)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn digests() {
        assert_eq!(hex(Kind::Md5, b"abc"), "900150983cd24fb0d6963f7d28e17f72");
        assert_eq!(
            hex(Kind::Sha1, b"abc"),
            "a9993e364706816aba3e25717850c26c9cd0d89d"
        );
        assert_eq!(
            hex(Kind::Sha256, b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert!(hex(Kind::Sha512, b"abc").starts_with("ddaf35a193617aba"));
    }
}
