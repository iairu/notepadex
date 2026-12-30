//! Two processes of NotepadEX meet over a port of this computer. Both show
//! that they know a secret, without saying it: any program can connect to a
//! port, and another one may have it by now.

use sha2::{Digest, Sha256};
use std::io::{self, Read, Write};
use std::net::TcpStream;
use std::time::Duration;

const PATIENCE: Duration = Duration::from_secs(2);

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

/// The side that connects: nothing is said to a process that does not know
/// the secret. `greeting` says what for.
pub fn greet(s: &mut TcpStream, greeting: &[u8; 8], secret: &str) -> io::Result<()> {
    patient(s, Some(PATIENCE))?;
    s.set_nodelay(true)?;
    let ours = random()?;
    s.write_all(greeting)?;
    s.write_all(&ours)?;
    let theirs = read::<32>(s)?;
    if read::<32>(s)? != proof(secret, b"host", &ours, &theirs) {
        return Err(refuse());
    }
    s.write_all(&proof(secret, b"user", &ours, &theirs))?;
    patient(s, None)
}

/// The side that listens.
pub fn answer(s: &mut TcpStream, greeting: &[u8; 8], secret: &str) -> io::Result<()> {
    patient(s, Some(PATIENCE))?;
    s.set_nodelay(true)?;
    if &read::<8>(s)? != greeting {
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
        let t = std::thread::spawn(move || answer(&mut l.accept().unwrap().0, b"nextest1", host));
        let mut s = TcpStream::connect(at).unwrap();
        let mine = greet(&mut s, b"nextest1", user);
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
}
