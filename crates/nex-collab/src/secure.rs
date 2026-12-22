//! The encrypted connection: the Noise protocol, pattern `NNpsk0`, over
//! TCP. The key both sides share is the secret of the invitation, so only
//! somebody who has the invitation gets past the handshake, and each
//! connection has keys of its own: a recorded one stays closed to somebody
//! who gets the invitation later.
//!
//! A message is sent as its length and bytes, cut into Noise messages of
//! at most 64 KB, each with its own length in front.

use sha2::{Digest, Sha256};
use snow::{Builder, HandshakeState, StatelessTransportState};
use std::io::{self, Read, Write};
use std::net::TcpStream;
use std::sync::Arc;
use std::time::Duration;

const PATTERN: &str = "Noise_NNpsk0_25519_ChaChaPoly_BLAKE2s";
const PROLOGUE: &[u8] = b"NotepadEX collaboration 1";
/// The most one Noise message holds, and what encryption adds to it.
const NOISE_MAX: usize = 65535;
const TAG: usize = 16;
/// The largest message taken: a document's text and its edits.
const MAX_MESSAGE: usize = 256 << 20;
/// How long the handshake may take.
const HANDSHAKE: Duration = Duration::from_secs(10);

/// What the invitation proves: made at random for each session.
pub type Secret = [u8; 16];

fn bad(what: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, what.to_string())
}

pub fn random<const N: usize>() -> [u8; N] {
    let mut b = [0u8; N];
    getrandom::fill(&mut b).expect("the system has random numbers");
    b
}

fn key(secret: &Secret) -> [u8; 32] {
    let mut h = Sha256::new();
    h.update(b"NotepadEX invitation\0");
    h.update(secret);
    h.finalize().into()
}

fn state(secret: &Secret, first: bool) -> io::Result<HandshakeState> {
    let key = key(secret);
    let build = || {
        let b = Builder::new(PATTERN.parse()?)
            .prologue(PROLOGUE)?
            .psk(0, &key)?;
        if first {
            b.build_initiator()
        } else {
            b.build_responder()
        }
    };
    build().map_err(|e: snow::Error| io::Error::other(e.to_string()))
}

fn write_frame(w: &mut impl Write, bytes: &[u8]) -> io::Result<()> {
    w.write_all(&(bytes.len() as u16).to_be_bytes())?;
    w.write_all(bytes)
}

fn read_frame(r: &mut impl Read, buf: &mut Vec<u8>) -> io::Result<()> {
    let mut len = [0u8; 2];
    r.read_exact(&mut len)?;
    buf.resize(u16::from_be_bytes(len) as usize, 0);
    r.read_exact(buf)
}

/// The two directions of an encrypted connection.
pub type Halves = (Receiver, Sender);

fn halves(stream: TcpStream, state: HandshakeState) -> io::Result<Halves> {
    let keys = state
        .into_stateless_transport_mode()
        .map_err(|e| io::Error::other(e.to_string()))?;
    let keys = Arc::new(keys);
    Ok((
        Receiver {
            stream: stream.try_clone()?,
            keys: keys.clone(),
            count: 0,
        },
        Sender {
            stream,
            keys,
            count: 0,
        },
    ))
}

/// Greets the hub over a new connection.
pub fn connect(mut stream: TcpStream, secret: &Secret) -> io::Result<Halves> {
    stream.set_nodelay(true)?;
    stream.set_read_timeout(Some(HANDSHAKE))?;
    stream.set_write_timeout(Some(HANDSHAKE))?;
    let mut noise = state(secret, true)?;
    let (mut out, mut buf) = ([0u8; 256], Vec::new());
    let n = noise
        .write_message(&[], &mut out)
        .map_err(|e| io::Error::other(e.to_string()))?;
    write_frame(&mut stream, &out[..n])?;
    read_frame(&mut stream, &mut buf)?;
    noise
        .read_message(&buf, &mut out)
        .map_err(|_| bad("the other side does not know this invitation"))?;
    halves(stream, noise)
}

/// Greets somebody who connected. `secrets` are the invitations taken;
/// also returns which one it was.
pub fn accept(mut stream: TcpStream, secrets: &[Secret]) -> io::Result<(usize, Halves)> {
    stream.set_nodelay(true)?;
    stream.set_read_timeout(Some(HANDSHAKE))?;
    stream.set_write_timeout(Some(HANDSHAKE))?;
    let (mut out, mut buf) = ([0u8; 256], Vec::new());
    read_frame(&mut stream, &mut buf)?;
    if buf.len() > out.len() {
        return Err(bad("not an invitation"));
    }
    for (i, secret) in secrets.iter().enumerate() {
        let mut noise = state(secret, false)?;
        if noise.read_message(&buf, &mut out).is_err() {
            continue;
        }
        let n = noise
            .write_message(&[], &mut out)
            .map_err(|e| io::Error::other(e.to_string()))?;
        write_frame(&mut stream, &out[..n])?;
        return Ok((i, halves(stream, noise)?));
    }
    Err(bad("an invitation that is not of this session"))
}

pub struct Receiver {
    stream: TcpStream,
    keys: Arc<StatelessTransportState>,
    count: u64,
}

impl Receiver {
    pub fn stream(&self) -> &TcpStream {
        &self.stream
    }

    fn chunk(&mut self, cipher: &mut Vec<u8>, plain: &mut [u8]) -> io::Result<usize> {
        read_frame(&mut self.stream, cipher)?;
        let n = self
            .keys
            .read_message(self.count, cipher, plain)
            .map_err(|_| bad("a message that was changed on the way"))?;
        self.count += 1;
        Ok(n)
    }

    pub fn receive(&mut self) -> io::Result<Vec<u8>> {
        let (mut cipher, mut plain) = (Vec::new(), vec![0u8; NOISE_MAX]);
        let n = self.chunk(&mut cipher, &mut plain)?;
        let Some((len, first)) = plain[..n].split_first_chunk::<4>() else {
            return Err(bad("an empty message"));
        };
        let len = u32::from_be_bytes(*len) as usize;
        if len > MAX_MESSAGE {
            return Err(bad("a message that is too large"));
        }
        // grows with what arrives, not with what was announced
        let mut message = first.to_vec();
        while message.len() < len {
            let n = self.chunk(&mut cipher, &mut plain)?;
            if n == 0 {
                return Err(bad("an empty message"));
            }
            message.extend_from_slice(&plain[..n]);
        }
        if message.len() != len {
            return Err(bad("a message longer than announced"));
        }
        Ok(message)
    }
}

pub struct Sender {
    stream: TcpStream,
    keys: Arc<StatelessTransportState>,
    count: u64,
}

impl Sender {
    pub fn stream(&self) -> &TcpStream {
        &self.stream
    }

    pub fn send(&mut self, message: &[u8]) -> io::Result<()> {
        if message.len() > MAX_MESSAGE {
            return Err(bad("a message that is too large"));
        }
        let mut plain = Vec::with_capacity(message.len() + 4);
        plain.extend_from_slice(&(message.len() as u32).to_be_bytes());
        plain.extend_from_slice(message);
        let mut out = Vec::with_capacity(plain.len() + 64);
        let mut cipher = vec![0u8; NOISE_MAX];
        for part in plain.chunks(NOISE_MAX - TAG) {
            let n = self
                .keys
                .write_message(self.count, part, &mut cipher)
                .map_err(|e| io::Error::other(e.to_string()))?;
            self.count += 1;
            write_frame(&mut out, &cipher[..n])?;
        }
        self.stream.write_all(&out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;

    fn both(a: Secret, b: Vec<Secret>) -> (io::Result<Halves>, io::Result<(usize, Halves)>) {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let to = l.local_addr().unwrap();
        let t = std::thread::spawn(move || connect(TcpStream::connect(to).unwrap(), &a));
        let there = accept(l.accept().unwrap().0, &b);
        (t.join().unwrap(), there)
    }

    #[test]
    fn messages_of_any_size_arrive() {
        let (here, there) = both([1; 16], vec![[2; 16], [1; 16]]);
        let ((mut r, mut s), (which, (mut tr, mut ts))) = (here.unwrap(), there.unwrap());
        assert_eq!(which, 1);
        let big: Vec<u8> = (0..300_000u32).map(|i| i as u8).collect();
        let sent = big.clone();
        let t = std::thread::spawn(move || {
            s.send(b"").unwrap();
            s.send(b"hello").unwrap();
            s.send(&sent).unwrap();
        });
        assert_eq!(tr.receive().unwrap(), b"");
        assert_eq!(tr.receive().unwrap(), b"hello");
        assert_eq!(tr.receive().unwrap(), big);
        t.join().unwrap();
        ts.send(b"back").unwrap();
        assert_eq!(r.receive().unwrap(), b"back");
    }

    #[test]
    fn another_invitation_is_refused() {
        let (here, there) = both([1; 16], vec![[2; 16]]);
        assert!(here.is_err() && there.is_err());
    }
}
