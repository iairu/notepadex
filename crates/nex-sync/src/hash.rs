use sha2::{Digest, Sha256};

const BLOCK: usize = 4 * 1024 * 1024;

/// Dropbox's `content_hash`: SHA-256 over the SHA-256 of each 4 MiB block,
/// in lowercase hexadecimal. Equal hashes mean equal content, which lets
/// the engine compare a local document with the cloud without a download.
pub fn content_hash(bytes: &[u8]) -> String {
    let mut outer = Sha256::new();
    for block in bytes.chunks(BLOCK) {
        outer.update(Sha256::digest(block));
    }
    hex(&outer.finalize())
}

pub(crate) fn hex(bytes: &[u8]) -> String {
    let mut s = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        s.push_str(&format!("{b:02x}"));
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_and_small() {
        // SHA-256 of no blocks at all.
        assert_eq!(
            content_hash(b""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        // One block: sha256(sha256("abc")).
        assert_eq!(
            content_hash(b"abc"),
            "4f8b42c22dd3729b519ba6f68d2da7cc5b2d606d05daed5ad5128cc03e6c6358"
        );
    }

    #[test]
    fn block_boundary_changes_the_hash() {
        let a = vec![7u8; BLOCK];
        let mut b = a.clone();
        b.push(7);
        assert_ne!(content_hash(&a), content_hash(&b));
    }
}
