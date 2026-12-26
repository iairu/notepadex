//! The damage itself.

/// SplitMix64: small, and the same on every system.
pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Rng {
        Rng(seed)
    }

    pub fn number(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// A number below `n`; 0 when `n` is 0.
    pub fn below(&mut self, n: usize) -> usize {
        if n == 0 {
            0
        } else {
            (self.number() % n as u64) as usize
        }
    }
}

/// Files do not grow beyond this.
const LARGEST: usize = 1 << 20;

/// What readers often trip over.
const TOKENS: &[&[u8]] = &[
    b"0",
    b"-1",
    b"1e308",
    b"-1e308",
    b"NaN",
    b"1e-320",
    b"2147483648",
    b"4294967295",
    b"9223372036854775807",
    b"18446744073709551616",
    b"99999999999999999999999999",
    b"\0",
    b"\r",
    b"\n",
    b"\"",
    b"'",
    b"\\",
    b"\\u",
    b"\\ud800",
    b"%",
    b"%f",
    b"&",
    b"&#0;",
    b"&#x110000;",
    b"<",
    b"</",
    b"<!--",
    b"<![CDATA[",
    b"[",
    b"{",
    b"}",
    b"]",
    b":",
    b",",
    b"&a *a",
    b"null",
    b"true",
    b"\xEF\xBB\xBF",
    b"\xFF\xFE",
    b"\xC3",
    "\u{1F468}\u{200D}\u{1F469}".as_bytes(),
    "\u{0130}\u{1E9E}\u{FB03}".as_bytes(),
    "e\u{0301}\u{202E}".as_bytes(),
];

/// Nested deeply, these overflow the stack of a reader that calls itself.
const OPENERS: &[(&str, &str)] = &[
    ("[", "]"),
    ("{\"a\":", "}"),
    ("(", ")"),
    ("<a>", "</a>"),
    ("<div>", "</div>"),
    ("- ", ""),
    ("> ", ""),
    ("**a ", "**"),
    ("{", "}"),
];

/// `sample` with one to eight kinds of damage. `others` are samples to take
/// pieces from.
pub fn damage(sample: &[u8], others: &[Vec<u8>], rng: &mut Rng) -> Vec<u8> {
    let mut out = sample.to_vec();
    // half of the files get one kind, so that readers get far into them
    let kinds = [1, 1 + rng.below(8)][rng.below(2)];
    for _ in 0..kinds {
        once(&mut out, others, rng);
        out.truncate(LARGEST);
    }
    out
}

/// A piece of `len` bytes, more often a short one.
fn piece(len: usize, rng: &mut Rng) -> std::ops::Range<usize> {
    let from = rng.below(len);
    let most = if rng.below(4) == 0 { len } else { 32 };
    let to = (from + 1 + rng.below(most)).min(len);
    from..to
}

fn once(out: &mut Vec<u8>, others: &[Vec<u8>], rng: &mut Rng) {
    let len = out.len();
    match rng.below(12) {
        0 if len > 0 => {
            let at = rng.below(len);
            out[at] ^= 1 << rng.below(8);
        }
        1 if len > 0 => {
            let at = rng.below(len);
            out[at] = rng.number() as u8;
        }
        2 => out.truncate(rng.below(len + 1)),
        3 if len > 0 => {
            out.drain(piece(len, rng));
        }
        4 if len > 0 => {
            let copy = out[piece(len, rng)].to_vec();
            let times = 1 + rng.below(if copy.len() < 64 { 300 } else { 3 });
            let at = rng.below(len + 1);
            out.splice(at..at, copy.repeat(times));
        }
        5 if len > 0 => {
            let copy = out[piece(len, rng)].to_vec();
            let to = piece(len, rng);
            out.splice(to, copy);
        }
        6 | 7 => {
            let token = TOKENS[rng.below(TOKENS.len())];
            let at = rng.below(len + 1);
            let over = if rng.below(2) == 0 { 0 } else { token.len() };
            let end = (at + over).min(len);
            out.splice(at..end, token.iter().copied());
        }
        8 | 9 => number(out, rng),
        10 => {
            let (open, close) = OPENERS[rng.below(OPENERS.len())];
            let deep = [20, 200, 2000, 20_000][rng.below(4)];
            let mut nest = open.repeat(deep);
            nest.push('1');
            nest.push_str(&close.repeat(deep));
            let at = rng.below(len + 1);
            out.splice(at..at, nest.into_bytes());
        }
        _ if !others.is_empty() => {
            let other = &others[rng.below(others.len())];
            if !other.is_empty() {
                let copy = other[piece(other.len(), rng)].to_vec();
                let at = rng.below(len + 1);
                out.splice(at..at, copy);
            }
        }
        _ => {}
    }
}

/// Changes a number: one written in digits, or else 1, 2 or 4 bytes to a
/// value at the edge of what they hold.
fn number(out: &mut Vec<u8>, rng: &mut Rng) {
    let len = out.len();
    if len == 0 {
        return;
    }
    let from = rng.below(len);
    let digit = (from..len)
        .take(4096)
        .find(|&i| out[i].is_ascii_digit())
        .filter(|_| rng.below(4) != 0);
    if let Some(at) = digit {
        let end = (at..len).find(|&i| !out[i].is_ascii_digit()).unwrap_or(len);
        // the first eleven tokens are numbers
        out.splice(at..end, TOKENS[rng.below(11)].iter().copied());
        return;
    }
    let edge = [
        0u32,
        1,
        0x7F,
        0xFF,
        0x7FFF,
        0xFFFF,
        0x7FFF_FFFF,
        0xFFFF_FFFF,
    ];
    let value = edge[rng.below(edge.len())];
    let bytes = if rng.below(2) == 0 {
        value.to_le_bytes()
    } else {
        value.to_be_bytes()
    };
    let size = [1, 2, 4][rng.below(3)];
    for (i, b) in bytes.iter().take(size).enumerate() {
        if let Some(o) = out.get_mut(from + i) {
            *o = *b;
        }
    }
}

/// The files in a .zip: their names and bytes.
pub type Parts = Vec<(String, Vec<u8>)>;

/// Damages a file that is a .zip (Word, Excel, EPUB): mostly one of the files
/// in it, so that the damage gets past the .zip's own checksums, and
/// otherwise the .zip. `unpack` and `pack` read and write it.
pub fn zip_parts(
    sample: &[u8],
    unpack: fn(&[u8]) -> Parts,
    pack: fn(&Parts) -> Vec<u8>,
    rng: &mut Rng,
) -> Vec<u8> {
    let mut parts = unpack(sample);
    if parts.is_empty() || rng.below(5) == 0 {
        return damage(sample, &[], rng);
    }
    for _ in 0..1 + rng.below(3) {
        let i = rng.below(parts.len());
        let others: Vec<Vec<u8>> = vec![parts[rng.below(parts.len())].1.clone()];
        parts[i].1 = damage(&parts[i].1, &others, rng);
    }
    if rng.below(10) == 0 {
        parts.remove(rng.below(parts.len()));
    }
    pack(&parts)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_same_seed_makes_the_same_damage() {
        let sample = br#"{"a": [1, 2, 3], "b": "text"}"#;
        let make = |seed| damage(sample, &[b"other".to_vec()], &mut Rng::new(seed));
        for seed in 0..500 {
            assert_eq!(make(seed), make(seed));
            assert!(make(seed).len() <= LARGEST);
        }
        assert!((0..500).filter(|&s| make(s) != sample).count() > 450);
    }

    #[test]
    fn an_empty_file_can_be_damaged() {
        for seed in 0..500 {
            damage(b"", &[], &mut Rng::new(seed));
        }
    }
}
