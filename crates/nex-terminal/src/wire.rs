//! What NotepadEX and a host say to each other: parts of a letter, a length
//! and that many bytes. A newer NotepadEX talks to hosts of an older one
//! after an update, so a letter never changes its meaning, and an unknown
//! one is passed over.

use std::io::{self, Read, Write};
use std::net::TcpStream;

// NotepadEX says:
/// What is typed.
pub const TYPED: u8 = b'i';
/// [`crate::Size`] from now on.
pub const SIZE: u8 = b's';
/// The sites the program may connect to: a list, or nothing for any.
pub const SITES: u8 = b'w';
/// How many seconds the program goes on once nobody is connected.
pub const ALONE: u8 = b'l';
/// End the program.
pub const END: u8 = b'k';

// The host says:
/// [`crate::Info`], first of all, or
pub const INFO: u8 = b'h';
/// why the program did not start.
pub const FAILED: u8 = b'f';
/// What was written before, and [`crate::Size`] it was written in.
pub const PAST: u8 = b'p';
pub const PAST_SIZE: u8 = b'z';
/// That was all of it: from here on it is new.
pub const NOW: u8 = b'e';
pub const OUTPUT: u8 = b'o';
/// The program ended, with this code.
pub const EXIT: u8 = b'x';
/// A connection was refused ([`nex_fence::Connection`]).
pub const REFUSED: u8 = b'r';

/// The longest part that is taken.
const LONGEST: usize = 256 << 20;
/// Said by who connects.
const GREETING: &[u8; 8] = b"nexterm1";

pub use nex_share::meet::{hex, random};

pub fn send(to: &mut impl Write, kind: u8, bytes: &[u8]) -> io::Result<()> {
    let mut part = Vec::with_capacity(bytes.len() + 5);
    part.push(kind);
    part.extend((bytes.len() as u32).to_le_bytes());
    part.extend(bytes);
    to.write_all(&part)
}

pub fn receive(from: &mut impl Read) -> io::Result<(u8, Vec<u8>)> {
    let mut head = [0; 5];
    from.read_exact(&mut head)?;
    let n = u32::from_le_bytes([head[1], head[2], head[3], head[4]]) as usize;
    if n > LONGEST {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let mut bytes = vec![0; n];
    from.read_exact(&mut bytes)?;
    Ok((head[0], bytes))
}

/// NotepadEX's side.
pub fn greet(s: &mut TcpStream, secret: &str) -> io::Result<()> {
    nex_share::meet::greet(s, GREETING, secret)
}

/// The host's side.
pub fn answer(s: &mut TcpStream, secret: &str) -> io::Result<()> {
    nex_share::meet::answer(s, GREETING, secret)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parts_arrive_whole() {
        let mut b = Vec::new();
        send(&mut b, TYPED, "ž".as_bytes()).unwrap();
        send(&mut b, END, &[]).unwrap();
        let mut from = &b[..];
        assert_eq!(
            receive(&mut from).unwrap(),
            (TYPED, "ž".as_bytes().to_vec())
        );
        assert_eq!(receive(&mut from).unwrap(), (END, Vec::new()));
        assert!(receive(&mut from).is_err());
        let mut long = vec![TYPED];
        long.extend(u32::MAX.to_le_bytes());
        assert!(receive(&mut &long[..]).is_err());
    }
}
