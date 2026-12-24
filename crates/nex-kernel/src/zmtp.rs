//! Just enough ZeroMQ to talk to a Jupyter kernel: the ZMTP 3.0 wire
//! protocol (rfc.zeromq.org/spec/23) with the NULL mechanism, as a
//! client (DEALER or SUB) over TCP, so no native libzmq is needed.
//!
//! A peer that speaks ZMTP 3.1 talks 3.0 to us, as the spec asks: no
//! heartbeats, and a SUB socket subscribes with a message (`\x01` and the
//! topic), not a SUBSCRIBE command.

use std::io::{self, Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::time::Duration;

/// The kind of socket we are.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SocketType {
    Dealer,
    Sub,
}

impl SocketType {
    fn name(self) -> &'static str {
        match self {
            SocketType::Dealer => "DEALER",
            SocketType::Sub => "SUB",
        }
    }
}

const FLAG_MORE: u8 = 0x01;
const FLAG_LONG: u8 = 0x02;
const FLAG_COMMAND: u8 = 0x04;

/// A connected socket. Reading and writing can go on in two threads,
/// each with its own [`Socket::try_clone`].
pub struct Socket {
    stream: TcpStream,
}

impl Socket {
    /// Connects to `addr` and greets the peer as a `kind` socket.
    pub fn connect(addr: SocketAddr, kind: SocketType, timeout: Duration) -> io::Result<Socket> {
        Socket::connect_as(addr, kind, b"", timeout)
    }

    /// [`Socket::connect`] with a routing identity: a kernel asks for input
    /// on its stdin channel under the identity the code came from on its
    /// shell channel, so both have to be the same.
    pub fn connect_as(
        addr: SocketAddr,
        kind: SocketType,
        identity: &[u8],
        timeout: Duration,
    ) -> io::Result<Socket> {
        let stream = TcpStream::connect_timeout(&addr, timeout)?;
        stream.set_nodelay(true)?;
        Socket::handshake_as(stream, kind, identity, timeout)
    }

    /// Greets the peer over a connected stream (also for tests).
    pub fn handshake(stream: TcpStream, kind: SocketType, timeout: Duration) -> io::Result<Socket> {
        Socket::handshake_as(stream, kind, b"", timeout)
    }

    /// [`Socket::handshake`] with a routing identity.
    pub fn handshake_as(
        stream: TcpStream,
        kind: SocketType,
        identity: &[u8],
        timeout: Duration,
    ) -> io::Result<Socket> {
        stream.set_read_timeout(Some(timeout))?;
        let mut s = Socket { stream };
        s.stream.write_all(&greeting())?;
        let mut peer = [0u8; 64];
        s.stream.read_exact(&mut peer)?;
        if peer[0] != 0xFF || peer[9] != 0x7F {
            return Err(bad("not a ZeroMQ peer"));
        }
        if peer[10] < 3 {
            return Err(bad("the peer speaks an old ZeroMQ (ZMTP 1 or 2)"));
        }
        let mechanism: Vec<u8> = peer[12..32]
            .iter()
            .copied()
            .take_while(|b| *b != 0)
            .collect();
        if mechanism != b"NULL" {
            return Err(bad(
                "the peer asks for a ZeroMQ security mechanism (not NULL)",
            ));
        }
        let mut props = Vec::new();
        property(&mut props, "Socket-Type", kind.name().as_bytes());
        if kind == SocketType::Dealer {
            property(&mut props, "Identity", identity);
        }
        s.send_command("READY", &props)?;
        // the peer's READY (or ERROR)
        loop {
            let (flags, body) = s.read_frame()?;
            if flags & FLAG_COMMAND == 0 {
                return Err(bad("the peer sent a message before READY"));
            }
            let (name, _) = command_name(&body)?;
            match name {
                b"READY" => break,
                b"ERROR" => return Err(bad("the peer refused the connection")),
                _ => {}
            }
        }
        s.stream.set_read_timeout(None)?;
        Ok(s)
    }

    pub fn try_clone(&self) -> io::Result<Socket> {
        Ok(Socket {
            stream: self.stream.try_clone()?,
        })
    }

    /// Sends a message of several frames.
    pub fn send(&mut self, frames: &[&[u8]]) -> io::Result<()> {
        let mut out = Vec::new();
        for (i, f) in frames.iter().enumerate() {
            let more = if i + 1 < frames.len() { FLAG_MORE } else { 0 };
            frame(&mut out, more, f);
        }
        if frames.is_empty() {
            frame(&mut out, 0, b"");
        }
        self.stream.write_all(&out)
    }

    /// Subscribes a SUB socket to messages starting with `topic` (empty:
    /// all of them).
    pub fn subscribe(&mut self, topic: &[u8]) -> io::Result<()> {
        let mut m = vec![1u8];
        m.extend_from_slice(topic);
        self.send(&[&m])
    }

    /// Waits for the next message; commands in between are passed over.
    pub fn recv(&mut self) -> io::Result<Vec<Vec<u8>>> {
        let mut frames = Vec::new();
        loop {
            let (flags, body) = self.read_frame()?;
            if flags & FLAG_COMMAND != 0 {
                continue;
            }
            frames.push(body);
            if flags & FLAG_MORE == 0 {
                return Ok(frames);
            }
        }
    }

    pub fn shutdown(&self) {
        let _ = self.stream.shutdown(std::net::Shutdown::Both);
    }

    fn send_command(&mut self, name: &str, data: &[u8]) -> io::Result<()> {
        let mut body = vec![name.len() as u8];
        body.extend_from_slice(name.as_bytes());
        body.extend_from_slice(data);
        let mut out = Vec::new();
        frame(&mut out, FLAG_COMMAND, &body);
        self.stream.write_all(&out)
    }

    fn read_frame(&mut self) -> io::Result<(u8, Vec<u8>)> {
        let mut flags = [0u8; 1];
        self.stream.read_exact(&mut flags)?;
        let flags = flags[0];
        let len = if flags & FLAG_LONG != 0 {
            let mut n = [0u8; 8];
            self.stream.read_exact(&mut n)?;
            u64::from_be_bytes(n)
        } else {
            let mut n = [0u8; 1];
            self.stream.read_exact(&mut n)?;
            n[0] as u64
        };
        if len > 1 << 31 {
            return Err(bad("frame too large"));
        }
        let mut body = vec![0u8; len as usize];
        self.stream.read_exact(&mut body)?;
        Ok((flags, body))
    }
}

/// Our greeting: ZMTP 3.0, NULL mechanism, as a client.
fn greeting() -> [u8; 64] {
    let mut g = [0u8; 64];
    g[0] = 0xFF;
    g[9] = 0x7F;
    g[10] = 3;
    g[11] = 0;
    g[12..16].copy_from_slice(b"NULL");
    g
}

fn frame(out: &mut Vec<u8>, flags: u8, body: &[u8]) {
    if body.len() > 255 {
        out.push(flags | FLAG_LONG);
        out.extend_from_slice(&(body.len() as u64).to_be_bytes());
    } else {
        out.push(flags);
        out.push(body.len() as u8);
    }
    out.extend_from_slice(body);
}

fn property(out: &mut Vec<u8>, name: &str, value: &[u8]) {
    out.push(name.len() as u8);
    out.extend_from_slice(name.as_bytes());
    out.extend_from_slice(&(value.len() as u32).to_be_bytes());
    out.extend_from_slice(value);
}

fn command_name(body: &[u8]) -> io::Result<(&[u8], &[u8])> {
    let n = *body.first().ok_or_else(|| bad("empty command"))? as usize;
    if body.len() < 1 + n {
        return Err(bad("short command"));
    }
    Ok((&body[1..1 + n], &body[1 + n..]))
}

fn bad(msg: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, msg.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;

    /// A peer that speaks ZMTP as libzmq's ROUTER would, enough to test.
    fn fake_peer(listener: TcpListener) -> std::thread::JoinHandle<Vec<Vec<u8>>> {
        std::thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            let mut s =
                Socket::handshake(stream, SocketType::Dealer, Duration::from_secs(5)).unwrap();
            let got = s.recv().unwrap();
            let long = vec![7u8; 300];
            s.send(&[b"<IDS|MSG>", &long]).unwrap();
            got
        })
    }

    #[test]
    fn handshake_and_messages() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let peer = fake_peer(listener);
        let mut s = Socket::connect(addr, SocketType::Dealer, Duration::from_secs(5)).unwrap();
        s.send(&[b"a", b"", b"bc"]).unwrap();
        let reply = s.recv().unwrap();
        assert_eq!(reply[0], b"<IDS|MSG>");
        assert_eq!(reply[1].len(), 300);
        assert_eq!(
            peer.join().unwrap(),
            vec![b"a".to_vec(), Vec::new(), b"bc".to_vec()]
        );
    }
}
