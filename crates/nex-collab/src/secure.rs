//! The encrypted connection: the Noise protocol, pattern `NNpsk0`, over
//! TCP or through a relay ([`crate::relay`]). The key both sides share is the secret of the invitation, so only
//! somebody who has the invitation gets past the handshake, and each
//! connection has keys of its own: a recorded one stays closed to somebody
//! who gets the invitation later.
//!
//! A message is sent as its length and bytes, cut into Noise messages of
//! at most 64 KB. Over TCP each has its own length in front; through a
//! relay each is a message of the WebSocket.

use sha2::{Digest, Sha256};
use snow::{Builder, HandshakeState, StatelessTransportState};
use std::io;
use std::sync::Arc;

#[cfg(not(target_arch = "wasm32"))]
pub use native::*;

const PATTERN: &str = "Noise_NNpsk0_25519_ChaChaPoly_BLAKE2s";
const PROLOGUE: &[u8] = b"NotepadEX collaboration 1";
/// The most one Noise message holds, and what encryption adds to it.
const NOISE_MAX: usize = 65535;
const TAG: usize = 16;
/// The largest message taken: a document's text and its edits.
const MAX_MESSAGE: usize = 256 << 20;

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

/// The hash of the token that proves who made a channel.
pub(crate) fn seal(token: &[u8; 16]) -> [u8; 16] {
    derive(b"NotepadEX channel seal\0", token)
}

pub(crate) fn derive<const N: usize>(what: &[u8], from: &[u8; 16]) -> [u8; N] {
    let mut h = Sha256::new();
    h.update(what);
    h.update(from);
    let hash = h.finalize();
    std::array::from_fn(|i| hash[i])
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

fn noise(e: snow::Error) -> io::Error {
    io::Error::other(e.to_string())
}

/// The two directions of an encrypted connection.
pub type Keys = (Sealer, Opener);

fn keys(state: HandshakeState) -> io::Result<Keys> {
    let hash = state.get_handshake_hash();
    let hash = std::array::from_fn(|i| hash.get(i).copied().unwrap_or_default());
    let keys = Arc::new(state.into_stateless_transport_mode().map_err(noise)?);
    let sealer = Sealer {
        keys: keys.clone(),
        count: 0,
    };
    let opener = Opener {
        keys,
        count: 0,
        message: None,
        hash,
    };
    Ok((sealer, opener))
}

/// The one who connects greets with this.
pub struct Greeting(HandshakeState);

impl Greeting {
    /// Also returns what to send.
    pub fn new(secret: &Secret) -> io::Result<(Greeting, Vec<u8>)> {
        let mut state = state(secret, true)?;
        let mut out = vec![0u8; 256];
        let n = state.write_message(&[], &mut out).map_err(noise)?;
        out.truncate(n);
        Ok((Greeting(state), out))
    }

    /// Takes the answer.
    pub fn answered(mut self, answer: &[u8]) -> io::Result<Keys> {
        self.0
            .read_message(answer, &mut [0u8; 256])
            .map_err(|_| bad("the other side does not know this invitation"))?;
        keys(self.0)
    }
}

/// Answers a greeting. `secrets` are the invitations taken; returns which
/// one it was, and what to send.
pub fn answer(secrets: &[Secret], greeting: &[u8]) -> io::Result<(usize, Vec<u8>, Keys)> {
    let mut out = vec![0u8; 256];
    if greeting.len() > out.len() {
        return Err(bad("not an invitation"));
    }
    for (i, secret) in secrets.iter().enumerate() {
        let mut state = state(secret, false)?;
        if state.read_message(greeting, &mut out).is_err() {
            continue;
        }
        let n = state.write_message(&[], &mut out).map_err(noise)?;
        out.truncate(n);
        return Ok((i, out, keys(state)?));
    }
    Err(bad("an invitation that is not of this session"))
}

/// Encrypts what is sent.
pub struct Sealer {
    keys: Arc<StatelessTransportState>,
    count: u64,
}

impl Sealer {
    /// Hands the Noise messages that `message` becomes to `send`.
    pub fn seal(
        &mut self,
        message: &[u8],
        mut send: impl FnMut(&[u8]) -> io::Result<()>,
    ) -> io::Result<()> {
        if message.len() > MAX_MESSAGE {
            return Err(bad("a message that is too large"));
        }
        let mut plain = Vec::with_capacity(message.len() + 4);
        plain.extend_from_slice(&(message.len() as u32).to_be_bytes());
        plain.extend_from_slice(message);
        let mut cipher = vec![0u8; NOISE_MAX.min(plain.len() + TAG)];
        for part in plain.chunks(NOISE_MAX - TAG) {
            let n = self
                .keys
                .write_message(self.count, part, &mut cipher)
                .map_err(noise)?;
            self.count += 1;
            send(&cipher[..n])?;
        }
        Ok(())
    }
}

/// Decrypts what arrives.
pub struct Opener {
    keys: Arc<StatelessTransportState>,
    count: u64,
    /// The message that is not whole yet, and how long it will be.
    message: Option<(usize, Vec<u8>)>,
    hash: [u8; 32],
}

impl Opener {
    /// What only the two sides of this connection have: the hash of its
    /// handshake.
    pub fn hash(&self) -> [u8; 32] {
        self.hash
    }

    /// Takes the next Noise message; returns the message it completes.
    pub fn open(&mut self, cipher: &[u8]) -> io::Result<Option<Vec<u8>>> {
        let mut plain = vec![0u8; cipher.len()];
        let n = self
            .keys
            .read_message(self.count, cipher, &mut plain)
            .map_err(|_| bad("a message that was changed on the way"))?;
        self.count += 1;
        plain.truncate(n);
        let (len, message) = match self.message.take() {
            // grows with what arrives, not with what was announced
            Some((len, mut message)) if n > 0 => {
                message.extend_from_slice(&plain);
                (len, message)
            }
            Some(_) => return Err(bad("an empty message")),
            None => {
                let Some((len, first)) = plain.split_first_chunk::<4>() else {
                    return Err(bad("an empty message"));
                };
                (u32::from_be_bytes(*len) as usize, first.to_vec())
            }
        };
        if len > MAX_MESSAGE {
            return Err(bad("a message that is too large"));
        }
        if message.len() > len {
            return Err(bad("a message longer than announced"));
        }
        if message.len() == len {
            return Ok(Some(message));
        }
        self.message = Some((len, message));
        Ok(None)
    }
}

/// Connections with a thread for each direction.
#[cfg(not(target_arch = "wasm32"))]
mod native {
    use super::*;
    use crate::relay::Pipe;
    use std::io::{Read, Write};
    use std::net::{Shutdown, TcpStream};
    use std::time::Duration;

    /// How long the handshake may take.
    // (Miri is a few hundred times slower)
    const HANDSHAKE: Duration = Duration::from_secs(if cfg!(miri) { 600 } else { 10 });

    /// A way to the other side.
    pub enum Wire {
        Tcp(TcpStream),
        /// It has time limits of its own.
        Relay(Pipe),
    }

    impl Wire {
        fn read(&mut self) -> io::Result<Vec<u8>> {
            match self {
                Wire::Tcp(s) => {
                    let mut len = [0u8; 2];
                    s.read_exact(&mut len)?;
                    let mut frame = vec![0; u16::from_be_bytes(len) as usize];
                    s.read_exact(&mut frame)?;
                    Ok(frame)
                }
                Wire::Relay(p) => p.receive(),
            }
        }

        fn write(&mut self, frame: &[u8]) -> io::Result<()> {
            match self {
                Wire::Tcp(s) => s.write_all(&framed(frame)),
                Wire::Relay(p) => p.send(frame),
            }
        }

        fn begin(&self) -> io::Result<()> {
            if let Wire::Tcp(s) = self {
                s.set_nodelay(true)?;
                s.set_read_timeout(Some(HANDSHAKE))?;
                s.set_write_timeout(Some(HANDSHAKE))?;
            }
            Ok(())
        }

        fn split(self, (sealer, opener): Keys) -> io::Result<Halves> {
            let (from, to) = match self {
                Wire::Tcp(s) => (Wire::Tcp(s.try_clone()?), Wire::Tcp(s)),
                Wire::Relay(p) => {
                    let (from, to) = p.split();
                    (Wire::Relay(from), Wire::Relay(to))
                }
            };
            Ok((Receiver { wire: from, opener }, Sender { wire: to, sealer }))
        }

        fn shutdown(&mut self, how: Shutdown) {
            match self {
                Wire::Tcp(s) => {
                    let _ = s.shutdown(how);
                }
                Wire::Relay(p) => p.close(),
            }
        }
    }

    fn framed(frame: &[u8]) -> Vec<u8> {
        [&(frame.len() as u16).to_be_bytes()[..], frame].concat()
    }

    /// The two directions of an encrypted connection.
    pub type Halves = (Receiver, Sender);

    /// Greets the hub over a new connection.
    pub fn connect(mut wire: Wire, secret: &Secret) -> io::Result<Halves> {
        wire.begin()?;
        let (greeting, first) = Greeting::new(secret)?;
        wire.write(&first)?;
        let keys = greeting.answered(&wire.read()?)?;
        wire.split(keys)
    }

    /// Greets somebody who connected. `secrets` are the invitations taken;
    /// also returns which one it was.
    pub fn accept(mut wire: Wire, secrets: &[Secret]) -> io::Result<(usize, Halves)> {
        wire.begin()?;
        let (which, reply, keys) = answer(secrets, &wire.read()?)?;
        wire.write(&reply)?;
        Ok((which, wire.split(keys)?))
    }

    pub struct Receiver {
        wire: Wire,
        opener: Opener,
    }

    impl Receiver {
        /// [`Opener::hash`].
        pub fn hash(&self) -> [u8; 32] {
            self.opener.hash()
        }

        /// Gives up when nothing arrives for this long.
        pub fn set_silence(&self, most: Duration) -> io::Result<()> {
            match &self.wire {
                Wire::Tcp(s) => s.set_read_timeout(Some(most)),
                Wire::Relay(_) => Ok(()),
            }
        }

        pub fn receive(&mut self) -> io::Result<Vec<u8>> {
            loop {
                let frame = self.wire.read()?;
                if let Some(message) = self.opener.open(&frame)? {
                    return Ok(message);
                }
            }
        }

        /// Ends the connection.
        pub fn close(&mut self) {
            self.wire.shutdown(Shutdown::Both);
        }
    }

    pub struct Sender {
        wire: Wire,
        sealer: Sealer,
    }

    impl Sender {
        /// Gives up when nothing can be sent for this long.
        pub fn set_silence(&self, most: Duration) -> io::Result<()> {
            match &self.wire {
                Wire::Tcp(s) => s.set_write_timeout(Some(most)),
                Wire::Relay(_) => Ok(()),
            }
        }

        pub fn send(&mut self, message: &[u8]) -> io::Result<()> {
            match &mut self.wire {
                Wire::Tcp(s) => {
                    let mut out = Vec::with_capacity(message.len() + 64);
                    self.sealer.seal(message, |frame| {
                        out.extend_from_slice(&framed(frame));
                        Ok(())
                    })?;
                    s.write_all(&out)
                }
                Wire::Relay(p) => self.sealer.seal(message, |frame| p.send(frame)),
            }
        }

        /// Nothing more is sent; what was sent still arrives.
        pub fn finish(&mut self) {
            self.wire.shutdown(Shutdown::Write);
        }

        /// Ends the connection.
        pub fn close(&mut self) {
            self.wire.shutdown(Shutdown::Both);
        }
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use super::*;
    use std::net::{TcpListener, TcpStream};

    fn both(a: Secret, b: Vec<Secret>) -> (io::Result<Halves>, io::Result<(usize, Halves)>) {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let to = l.local_addr().unwrap();
        let t = std::thread::spawn(move || connect(Wire::Tcp(TcpStream::connect(to).unwrap()), &a));
        let there = accept(Wire::Tcp(l.accept().unwrap().0), &b);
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
