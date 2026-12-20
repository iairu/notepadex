//! QuickXorHash, the content hash OneDrive reports for every file
//! (`file.hashes.quickXorHash`), on personal and work accounts alike.
//!
//! The bytes are XORed into a 160-bit ring, each one 11 bits further than
//! the one before; the length of the input is XORed into the last 64 bits.
//! The result is the 20 bytes of the ring in standard Base64.

use base64::engine::general_purpose::STANDARD;
use base64::Engine;

const WIDTH: usize = 160;
const SHIFT: usize = 11;

pub fn quick_xor_hash(bytes: &[u8]) -> String {
    let mut ring = [0u8; WIDTH / 8];
    for (i, &b) in bytes.iter().enumerate() {
        let bit = (i * SHIFT) % WIDTH;
        let (index, offset) = (bit / 8, bit % 8);
        // The byte lands on up to two bytes of the ring, wrapping around.
        let wide = (b as u16) << offset;
        ring[index] ^= wide as u8;
        ring[(index + 1) % ring.len()] ^= (wide >> 8) as u8;
    }
    let length = (bytes.len() as u64).to_le_bytes();
    let tail = ring.len() - length.len();
    for (i, b) in length.iter().enumerate() {
        ring[tail + i] ^= b;
    }
    STANDARD.encode(ring)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn check(input: &str, expected: &str) {
        let clean: String = input.chars().filter(|c| !c.is_whitespace()).collect();
        let bytes = STANDARD.decode(clean).unwrap();
        assert_eq!(quick_xor_hash(&bytes), expected, "{} bytes", bytes.len());
    }

    /// Vectors of rclone's implementation, which follows Microsoft's.
    #[test]
    fn known_vectors() {
        check("", "AAAAAAAAAAAAAAAAAAAAAAAAAAA=");
        check("Sg==", "SgAAAAAAAAAAAAAAAQAAAAAAAAA=");
        check("tbQ=", "taAFAAAAAAAAAAAAAgAAAAAAAAA=");
        check("eAV52qE=", "eChAHrQRCgAAAAAABQAAAAAAAAA=");
        check(
            "NbYXsp5/K6mR+NmHwExjvWeWDJFnXTKWVlzYHoesp2E=",
            "wjuAuWDiq04qDt1R8hHWDDcwVoQ=",
        );
        check(
            "YnF4smoy9hox2jBlJ3VUa4qyCRhOZbWcmFGIiszTT4zAdYHsqJazyg==",
            "arkIn+ELddmE8N34J9ydyFKW+9w=",
        );
        // Longer than the ring: the bytes wrap around it twice.
        check(
            "w0LGhqU1WXFbdavqDE4kAjEzWLGGzmTNikzqnsiXHx2KRReKVTxkv27u3UcEz9+lbMvYl4xFf2Z4
             aE1xRBBNd1Ke5C0zToSaYw5o4B/7X99nKK2/XaUX1byLow2aju2XJl2OpKpJg+tSJ2fmjIJTkfuY
             Uz574dFX6/VXxSxwGH/xQEAKS5TCsBK3CwnuG1p5SAsQq3gGVozDWyjEBcWDMdy8/AIFrj/y03Lf
             c/RNRCQTAfZbnf2QwV7sluw4fH3XJr07UoD0YqN+7XZzidtrwqMY26fpLZnyZjnBEt1FAZWO7RnK
             G5asg8xRk9YaDdedXdQSJAOy6bWEWlABj+tVAigBxavaluUH8LOj+yfCFldJjNLdi90fVHkUD/m4
             Mr5OtmupNMXPwuG3EQlqWUVpQoYpUYKLsk7a5Mvg6UFkiH596y5IbJEVCI1Kb3D1",
            "e3+wo77iKcILiZegnzyUNcjCdoQ=",
        );
    }
}
