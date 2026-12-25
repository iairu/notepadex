//! Which sequences of three characters a text has.

use crate::fold;

/// A sequence of three characters, as a number of [`GRAM_BITS`] bits.
pub(crate) type Gram = u32;

const GRAM_BITS: u32 = 22;

/// The bits a signature has for each different sequence of its text. With
/// three, about a quarter of them are set: a sequence that is not in the
/// text is taken to be there one time in four, and all six of an
/// eight-letter word one time in thousands.
const BITS_PER_GRAM: usize = 3;

/// The last three characters gone past.
#[derive(Default)]
pub(crate) struct Window {
    chars: u64,
    len: u32,
}

impl Window {
    /// The sequence that ends with `c`, once there are three characters.
    pub(crate) fn push(&mut self, c: char) -> Option<Gram> {
        const THREE: u64 = (1 << 63) - 1;
        self.chars = ((self.chars << 21) | u64::from(u32::from(fold(c)))) & THREE;
        self.len += 1;
        (self.len >= 3)
            .then(|| (self.chars.wrapping_mul(0x9E37_79B9_7F4A_7C15) >> (64 - GRAM_BITS)) as Gram)
    }
}

/// The sequences of a text, in a set that may hold more than those.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Signature(Box<[u8]>);

impl Signature {
    /// Its bytes, for the index on disk.
    pub fn bytes(&self) -> &[u8] {
        &self.0
    }

    pub fn from_bytes(bytes: &[u8]) -> Signature {
        Signature(bytes.into())
    }

    fn place(&self, gram: Gram) -> (usize, u8) {
        let bits = self.0.len() as u64 * 8;
        let bit = (u64::from(gram) * bits) >> GRAM_BITS;
        ((bit / 8) as usize, 1 << (bit % 8))
    }

    /// Whether the text may have `gram`; false is certain.
    pub(crate) fn has(&self, gram: Gram) -> bool {
        // (a text of less than three characters has no bytes)
        !self.0.is_empty() && {
            let (byte, bit) = self.place(gram);
            self.0[byte] & bit != 0
        }
    }
}

/// Makes signatures, one after the other.
pub struct Maker {
    /// A bit for each sequence already in `grams`.
    seen: Vec<u64>,
    grams: Vec<Gram>,
}

impl Default for Maker {
    fn default() -> Maker {
        Maker {
            seen: vec![0; 1 << (GRAM_BITS - 6)],
            grams: Vec::new(),
        }
    }
}

impl Maker {
    pub fn make(&mut self, text: &str) -> Signature {
        let mut window = Window::default();
        for gram in text.chars().filter_map(|c| window.push(c)) {
            let (word, bit) = (&mut self.seen[(gram >> 6) as usize], 1 << (gram & 63));
            if *word & bit == 0 {
                *word |= bit;
                self.grams.push(gram);
            }
        }
        let bits = (self.grams.len() * BITS_PER_GRAM).min(1 << GRAM_BITS);
        let mut out = Signature(vec![0; bits.div_ceil(8)].into());
        for gram in self.grams.drain(..) {
            self.seen[(gram >> 6) as usize] = 0;
            let (byte, bit) = out.place(gram);
            out.0[byte] |= bit;
        }
        out
    }
}
