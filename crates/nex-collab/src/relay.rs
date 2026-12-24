//! The way through a relay (crate nex-relay): for people who cannot
//! connect to the hub directly. Both sides open a WebSocket to the relay,
//! and it passes on what they send each other, which is as encrypted as on
//! a direct connection ([`crate::secure`]).

use crate::link::SILENCE;
pub use crate::Relay;
use crate::{Meeting, Through};
use futures_util::{SinkExt, StreamExt};
use std::io;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::Duration;
use tokio::net::TcpStream;
use tokio::runtime::Runtime;
use tokio::sync::{mpsc, watch};
use tokio::time::{sleep, timeout, Instant};
use tokio_tungstenite::tungstenite::protocol::{CloseFrame, WebSocketConfig};
use tokio_tungstenite::tungstenite::{self, Message};
use tokio_tungstenite::{Connector, MaybeTlsStream, WebSocketStream};

/// How long connecting to the relay, and the first message through it,
/// may take.
const PATIENCE: Duration = Duration::from_secs(12);
/// The hub's own connection says this often that it is there: proxies in
/// front of a relay close quiet ones.
const PING: Duration = Duration::from_secs(15);
/// The relay's reasons to close a connection (nex_relay).
const NOT_THERE: u16 = 4404;
const FULL: u16 = 4429;
const REPLACED: u16 = 4409;

type Socket = WebSocketStream<MaybeTlsStream<TcpStream>>;

/// The thread that all connections to relays run on.
fn runtime() -> io::Result<&'static Runtime> {
    static RUNTIME: OnceLock<Option<Runtime>> = OnceLock::new();
    RUNTIME
        .get_or_init(|| {
            tokio::runtime::Builder::new_multi_thread()
                .worker_threads(1)
                .thread_name("collab-relay")
                .enable_all()
                .build()
                .ok()
        })
        .as_ref()
        .ok_or_else(|| io::Error::other("no thread for the relay"))
}

/// Whom the relay's certificate may come from: whom the system trusts.
fn trust() -> Result<Arc<rustls::ClientConfig>, String> {
    static CONFIG: OnceLock<Result<Arc<rustls::ClientConfig>, String>> = OnceLock::new();
    CONFIG
        .get_or_init(|| {
            let mut roots = rustls::RootCertStore::empty();
            roots.add_parsable_certificates(rustls_native_certs::load_native_certs().certs);
            let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
            let config = rustls::ClientConfig::builder_with_provider(provider)
                .with_safe_default_protocol_versions()
                .map_err(|e| e.to_string())?
                .with_root_certificates(roots)
                .with_no_client_auth();
            Ok(Arc::new(config))
        })
        .clone()
}

async fn open(address: String) -> Result<Socket, String> {
    let connector = if address.starts_with("wss:") {
        let config = tokio::task::spawn_blocking(trust)
            .await
            .map_err(|e| e.to_string())??;
        Connector::Rustls(config)
    } else {
        Connector::Plain
    };
    let limits = WebSocketConfig::default()
        .max_message_size(Some(1 << 16))
        .max_frame_size(Some(1 << 16));
    let connecting = tokio_tungstenite::connect_async_tls_with_config(
        address,
        Some(limits),
        true,
        Some(connector),
    );
    match timeout(PATIENCE, connecting).await {
        Ok(Ok((socket, _))) => Ok(socket),
        Ok(Err(tungstenite::Error::Http(r))) => Err(match r.status().as_u16() {
            429 | 503 => "it has too many connections".into(),
            404 => "there is no relay at this address".into(),
            code => format!("it answers with error {code}"),
        }),
        Ok(Err(e)) => Err(e.to_string()),
        Err(_) => Err("it does not answer".into()),
    }
}

/// A connection through a relay, or one direction of it.
pub struct Pipe {
    from: Option<mpsc::Receiver<Vec<u8>>>,
    to: Option<mpsc::Sender<Vec<u8>>>,
    /// Why the relay closed the connection, when it did.
    closed: watch::Receiver<Option<u16>>,
}

fn gone() -> io::Error {
    io::ErrorKind::ConnectionReset.into()
}

impl Pipe {
    fn over(socket: Socket) -> Pipe {
        let (in_tx, from) = mpsc::channel(16);
        let (to, out_rx) = mpsc::channel(16);
        let (tell, closed) = watch::channel(None);
        tokio::spawn(pump(socket, in_tx, out_rx, tell));
        Pipe {
            from: Some(from),
            to: Some(to),
            closed,
        }
    }

    /// Waits for the next message.
    pub fn receive(&mut self) -> io::Result<Vec<u8>> {
        let from = self.from.as_mut().ok_or_else(gone)?;
        from.blocking_recv().ok_or_else(gone)
    }

    pub fn send(&mut self, message: &[u8]) -> io::Result<()> {
        let to = self.to.as_ref().ok_or_else(gone)?;
        to.blocking_send(message.to_vec()).map_err(|_| gone())
    }

    /// The directions: from the other side, and to it.
    pub fn split(self) -> (Pipe, Pipe) {
        let closed = self.closed.clone();
        (
            Pipe {
                from: self.from,
                to: None,
                closed,
            },
            Pipe { from: None, ..self },
        )
    }

    /// Ends this direction; what was sent still arrives.
    pub fn close(&mut self) {
        (self.from, self.to) = (None, None);
    }

    /// Tells, when a connection came to nothing, whether that was the
    /// relay's doing, and why.
    pub fn refusal(closed: &watch::Receiver<Option<u16>>) -> Option<&'static str> {
        match *closed.borrow() {
            Some(NOT_THERE) => Some("Nobody answers: the session may be over."),
            Some(FULL) => Some("The session or the relay is full."),
            _ => None,
        }
    }

    pub fn closed(&self) -> watch::Receiver<Option<u16>> {
        self.closed.clone()
    }
}

/// Moves the messages of one connection until it ends.
async fn pump(
    socket: Socket,
    arrived: mpsc::Sender<Vec<u8>>,
    mut leaving: mpsc::Receiver<Vec<u8>>,
    tell: watch::Sender<Option<u16>>,
) {
    let (mut sink, mut stream) = socket.split();
    let write = async {
        while let Some(m) = leaving.recv().await {
            let sent = timeout(SILENCE, sink.send(Message::Binary(m.into()))).await;
            if !matches!(sent, Ok(Ok(()))) {
                return false;
            }
        }
        // everything was sent
        matches!(timeout(SILENCE, sink.close()).await, Ok(Ok(())))
    };
    let read = async {
        let mut patience = PATIENCE;
        loop {
            match timeout(patience, stream.next()).await {
                Ok(Some(Ok(Message::Binary(m)))) => {
                    patience = SILENCE;
                    // when nobody takes them any more, reading goes on:
                    // what was sent last may still be on its way out
                    let _ = arrived.send(m.into()).await;
                }
                Ok(Some(Ok(Message::Close(frame)))) => {
                    let _ = tell.send(frame.map(|f: CloseFrame| f.code.into()));
                    return;
                }
                Ok(Some(Ok(_))) => {}
                _ => return,
            }
        }
    };
    tokio::pin!(write, read);
    tokio::select! {
        _ = &mut read => {}
        whole = &mut write => {
            if whole {
                // the other side gets the goodbye
                let _ = timeout(Duration::from_secs(5), read).await;
            }
        }
    }
}

/// Connects to the hub that waits at `meeting`.
pub fn join(meeting: &Meeting) -> Result<Pipe, String> {
    let address = meeting.address();
    runtime()
        .map_err(|e| e.to_string())?
        .block_on(async { open(address).await.map(Pipe::over) })
}

/// The hub's place at a relay; dropping it gives it up.
pub struct Registration {
    _stop: watch::Sender<()>,
}

/// For the hub of a channel, whose place at the relay another member may
/// take.
pub struct Yields {
    /// Looks whether somebody has it, when the connection was lost. May
    /// take a while.
    pub taken: Arc<dyn Fn() -> bool + Send + Sync>,
    /// Set when somebody has: this hub is at the relay no more.
    pub moved: Arc<AtomicBool>,
}

/// Why the hub's connection to the relay ended.
enum Why {
    /// Another one waits in its place.
    Replaced,
    Lost(String),
}

/// Waits at the relay for people who want in, connecting again whenever
/// the connection is lost. `greet` gets each of them.
pub fn host(
    relay: &Relay,
    key: [u8; 32],
    yields: Option<Yields>,
    tell: impl Fn(Through) + Send + Sync + 'static,
    greet: impl Fn(Pipe) + Send + Sync + 'static,
) -> Registration {
    let (stop, mut stopped) = watch::channel(());
    let relay = relay.clone();
    let runtime = match runtime() {
        Ok(r) => r,
        Err(e) => {
            tell(Through::Closed(e.to_string()));
            return Registration { _stop: stop };
        }
    };
    let greet = Arc::new(greet);
    runtime.spawn(async move {
        let staying = async {
            let mut pause = Duration::from_secs(1);
            loop {
                let start = Instant::now();
                let why = attend(&relay, &key, &tell, &greet).await;
                let moved = |y: &Yields| {
                    y.moved.store(true, Ordering::Relaxed);
                    tell(Through::Closed("the channel is open elsewhere".into()));
                };
                match (why, &yields) {
                    (Why::Replaced, Some(y)) => return moved(y),
                    (Why::Replaced, None) => {
                        tell(Through::Closed("the connection was lost".into()));
                    }
                    (Why::Lost(why), _) => tell(Through::Closed(why)),
                }
                if start.elapsed() > Duration::from_secs(60) {
                    pause = Duration::from_secs(1);
                }
                sleep(pause).await;
                pause = (pause * 2).min(Duration::from_secs(30));
                if let Some(y) = &yields {
                    let taken = y.taken.clone();
                    let taken = tokio::task::spawn_blocking(move || taken()).await;
                    if taken.unwrap_or(false) {
                        return moved(y);
                    }
                }
            }
        };
        tokio::select! {
            _ = staying => {}
            _ = stopped.changed() => {}
        }
    });
    Registration { _stop: stop }
}

/// One connection of the hub to the relay; returns why it ended.
async fn attend<G: Fn(Pipe) + Send + Sync + 'static>(
    relay: &Relay,
    key: &[u8; 32],
    tell: &impl Fn(Through),
    greet: &Arc<G>,
) -> Why {
    let lost = || Why::Lost("the connection was lost".into());
    let mut socket = match open(relay.at("host")).await {
        Ok(s) => s,
        Err(why) => return Why::Lost(why),
    };
    if socket
        .send(Message::Binary(key.to_vec().into()))
        .await
        .is_err()
    {
        return lost();
    }
    let mut heard = Instant::now();
    let mut ping = tokio::time::interval(PING);
    loop {
        let m = tokio::select! {
            m = socket.next() => m,
            _ = ping.tick() => {
                let sent = timeout(PATIENCE, socket.send(Message::Ping(Vec::new().into()))).await;
                if heard.elapsed() > PING * 3 || !matches!(sent, Ok(Ok(()))) {
                    return lost();
                }
                continue;
            }
        };
        heard = Instant::now();
        let text = match m {
            Some(Ok(Message::Text(t))) => t,
            Some(Ok(Message::Close(Some(f)))) if u16::from(f.code) == FULL => {
                return Why::Lost("it has too many sessions".into());
            }
            Some(Ok(Message::Close(Some(f)))) if u16::from(f.code) == REPLACED => {
                return Why::Replaced;
            }
            Some(Ok(Message::Close(_)) | Err(_)) | None => return lost(),
            Some(Ok(_)) => continue,
        };
        if text.as_str() == "ready" {
            tell(Through::Open);
        } else if let Some(ticket) = text.strip_prefix("guest ") {
            if !ticket.bytes().all(|b| b.is_ascii_hexdigit()) {
                continue;
            }
            let (address, greet) = (relay.at(&format!("accept/{ticket}")), greet.clone());
            tokio::spawn(async move {
                if let Ok(socket) = open(address).await {
                    greet(Pipe::over(socket));
                }
            });
        }
    }
}
