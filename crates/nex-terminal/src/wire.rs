//! What NotepadEX and a host say to each other: parts of a letter, a length
//! and that many bytes. A newer NotepadEX talks to hosts of an older one
//! after an update, so a letter never changes its meaning, and an unknown
//! one is passed over.

use sha2::{Digest, Sha256};
use std::io::{self, Read, Write};
use std::net::TcpStream;
use std::time::Duration;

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
const PATIENCE: Duration = Duration::from_secs(2);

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

pub fn random() -> io::Result<[u8; 32]> {
    let mut b = [0; 32];
    getrandom::fill(&mut b).map_err(|e| io::Error::other(e.to_string()))?;
    Ok(b)
}

pub fn hex(b: &[u8]) -> String {
    b.iter().map(|b| format!("{b:02x}")).collect()
}

/// Shows that `who` knows the secret, without saying it. (All parts have a
/// fixed length.)
fn proof(secret: &str, who: &[u8; 4], theirs: &[u8; 32], ours: &[u8; 32]) -> [u8; 32] {
    let mut h = Sha256::new();
    h.update(Sha256::digest(secret));
    h.update(who);
    h.update(theirs);
    h.update(ours);
    h.finalize().into()
}

fn read<const N: usize>(from: &mut impl Read) -> io::Result<[u8; N]> {
    let mut b = [0; N];
    from.read_exact(&mut b)?;
    Ok(b)
}

fn refuse() -> io::Error {
    io::ErrorKind::PermissionDenied.into()
}

fn patient(s: &TcpStream, limit: Option<Duration>) -> io::Result<()> {
    s.set_read_timeout(limit)?;
    s.set_write_timeout(limit)
}

/// NotepadEX's side: nothing is said to a host that does not know the
/// secret. Another program may have its port by now.
pub fn greet(s: &mut TcpStream, secret: &str) -> io::Result<()> {
    patient(s, Some(PATIENCE))?;
    s.set_nodelay(true)?;
    let ours = random()?;
    s.write_all(GREETING)?;
    s.write_all(&ours)?;
    let theirs = read::<32>(s)?;
    if read::<32>(s)? != proof(secret, b"host", &ours, &theirs) {
        return Err(refuse());
    }
    s.write_all(&proof(secret, b"user", &ours, &theirs))?;
    patient(s, None)
}

/// The host's side.
pub fn answer(s: &mut TcpStream, secret: &str) -> io::Result<()> {
    patient(s, Some(PATIENCE))?;
    s.set_nodelay(true)?;
    if &read::<8>(s)? != GREETING {
        return Err(refuse());
    }
    let theirs = read::<32>(s)?;
    let ours = random()?;
    s.write_all(&ours)?;
    s.write_all(&proof(secret, b"host", &theirs, &ours))?;
    if read::<32>(s)? != proof(secret, b"user", &theirs, &ours) {
        return Err(refuse());
    }
    patient(s, None)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;

    fn meet(host: &'static str, user: &str) -> (io::Result<()>, io::Result<()>) {
        let l = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let at = l.local_addr().unwrap();
        let t = std::thread::spawn(move || answer(&mut l.accept().unwrap().0, host));
        let mut s = TcpStream::connect(at).unwrap();
        let mine = greet(&mut s, user);
        drop(s);
        (mine, t.join().unwrap())
    }

    #[test]
    fn both_know_the_secret() {
        let (a, b) = meet("one", "one");
        assert!(a.is_ok() && b.is_ok());
        let (a, b) = meet("one", "two");
        assert!(a.is_err() && b.is_err());
    }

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
