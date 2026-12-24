//! The relay of File > Collaborate: a small server for people who cannot
//! connect to each other directly, because of a router, a shared address
//! or because one of them uses the web app.
//!
//! It only passes bytes on. What the participants send each other is
//! encrypted between them (nex-collab's `secure`) with the secret of the
//! invitation, which never comes here. The relay keeps nothing on disk and
//! writes no log of who connects.
//!
//! Everything is a WebSocket, which browsers can open and which passes
//! through the proxies of hosting services:
//!
//! * `/v1/host`: the NotepadEX that shares. Its first message is a random
//!   32-byte key; the room is named by the key's hash ([`room_of`]), so
//!   knowing the room (it is in the invitation) is not enough to take it
//!   over. The relay answers `ready`, and then `guest <ticket>` for
//!   everybody who wants in.
//! * `/v1/accept/<ticket>`: the one who shares takes that guest.
//! * `/v1/join/<room>`: a guest. Once accepted, the two connections are
//!   one: every binary message of one side goes to the other.
//!
//! `/` answers with a line of text, for health checks.

use axum::body::Body;
use axum::extract::ws::{CloseFrame, Message, WebSocket, WebSocketUpgrade};
use axum::extract::{Path, State};
use axum::http::{HeaderMap, Request, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Extension, Router};
use futures_util::{SinkExt, StreamExt};
use hyper_util::rt::{TokioIo, TokioTimer};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::net::{IpAddr, Ipv6Addr};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::net::TcpListener;
use tokio::sync::{mpsc, oneshot, Semaphore};
use tokio::time::{sleep, timeout, Instant};

/// The largest message passed on: one Noise message.
pub const MAX_MESSAGE: usize = 65535;
/// Why a connection was closed.
pub const CLOSE_NOT_THERE: u16 = 4404;
pub const CLOSE_REPLACED: u16 = 4409;
pub const CLOSE_FULL: u16 = 4429;

/// What one relay takes on.
#[derive(Debug, Clone)]
pub struct Limits {
    /// Sessions at once.
    pub rooms: usize,
    /// Guests of one session, those who wait included.
    pub guests: usize,
    /// Connections at once, and those from one address.
    pub sockets: usize,
    pub per_address: usize,
    /// Bytes a second that one side of a connection may send.
    pub rate: u64,
    /// How long the first message, and the one who shares, may take.
    pub patience: Duration,
    /// A connection that says nothing for this long is gone.
    pub silence: Duration,
    /// The header in which a proxy in front of the relay tells the
    /// address of the client. Without one, everybody behind that proxy
    /// would count as one address.
    pub address_header: Option<String>,
}

impl Default for Limits {
    fn default() -> Limits {
        Limits {
            rooms: 1000,
            guests: 40,
            sockets: 4000,
            per_address: 100,
            rate: 4 << 20,
            patience: Duration::from_secs(10),
            silence: Duration::from_secs(60),
            address_header: None,
        }
    }
}

type Name = [u8; 16];

/// The room of a host's key.
pub fn room_of(key: &[u8]) -> Name {
    let mut h = Sha256::new();
    h.update(b"NotepadEX relay room\0");
    h.update(key);
    let hash = h.finalize();
    std::array::from_fn(|i| hash[i])
}

fn hex(name: &Name) -> String {
    name.iter().map(|b| format!("{b:02x}")).collect()
}

fn unhex(text: &str) -> Option<Name> {
    if text.len() != 32 || !text.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let mut name = [0; 16];
    for (i, b) in name.iter_mut().enumerate() {
        *b = u8::from_str_radix(&text[2 * i..2 * i + 2], 16).ok()?;
    }
    Some(name)
}

struct Room {
    /// Which connection of the host it belongs to.
    by: u64,
    calls: mpsc::Sender<Name>,
    guests: Arc<AtomicUsize>,
}

type Accepted = (WebSocket, Seat);

struct Relay {
    limits: Limits,
    rooms: Mutex<HashMap<Name, Room>>,
    /// The guests who wait for the host to take them.
    tickets: Mutex<HashMap<Name, oneshot::Sender<Accepted>>>,
    seats: Mutex<HashMap<IpAddr, usize>>,
    next: Mutex<u64>,
}

/// A counted connection.
struct Seat {
    relay: Arc<Relay>,
    address: IpAddr,
}

impl Drop for Seat {
    fn drop(&mut self) {
        let mut seats = self.relay.seats.lock().unwrap();
        if let Some(n) = seats.get_mut(&self.address) {
            *n -= 1;
            if *n == 0 {
                seats.remove(&self.address);
            }
        }
    }
}

/// Counts one up while it lives.
struct Counted(Arc<AtomicUsize>);

impl Counted {
    fn below(n: Arc<AtomicUsize>, most: usize) -> Option<Counted> {
        let counted = Counted(n);
        (counted.0.fetch_add(1, Ordering::Relaxed) < most).then_some(counted)
    }
}

impl Drop for Counted {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::Relaxed);
    }
}

/// An IPv6 customer has a whole /64.
fn network(ip: IpAddr) -> IpAddr {
    match ip.to_canonical() {
        IpAddr::V6(a) => {
            Ipv6Addr::from(u128::from(a) & 0xffff_ffff_ffff_ffff_0000_0000_0000_0000).into()
        }
        v4 => v4,
    }
}

impl Relay {
    fn seat(self: &Arc<Self>, peer: IpAddr, headers: &HeaderMap) -> Result<Seat, StatusCode> {
        // what the client wrote itself comes first: only the last one is
        // the proxy's
        let told = self.limits.address_header.as_ref().and_then(|h| {
            let last = headers.get_all(h).iter().next_back()?.to_str().ok()?;
            last.rsplit(',').next()?.trim().parse().ok()
        });
        let address = network(told.unwrap_or(peer));
        let mut seats = self.seats.lock().unwrap();
        // every address has at least one connection
        if seats.values().sum::<usize>() >= self.limits.sockets {
            return Err(StatusCode::SERVICE_UNAVAILABLE);
        }
        let n = seats.entry(address).or_default();
        if *n >= self.limits.per_address {
            return Err(StatusCode::TOO_MANY_REQUESTS);
        }
        *n += 1;
        Ok(Seat {
            relay: self.clone(),
            address,
        })
    }
}

/// Serves until the process ends.
pub async fn serve(listener: TcpListener, limits: Limits) {
    // requests that are not WebSockets yet
    let visitors = Arc::new(Semaphore::new(limits.sockets));
    let patience = limits.patience;
    let app = Router::new()
        .route("/", get(|| async { "This is a NotepadEX relay.\n" }))
        .route("/v1/host", get(host))
        .route("/v1/accept/{ticket}", get(accept))
        .route("/v1/join/{room}", get(join))
        .with_state(Arc::new(Relay {
            limits,
            rooms: Mutex::default(),
            tickets: Mutex::default(),
            seats: Mutex::default(),
            next: Mutex::default(),
        }));
    loop {
        let (stream, peer) = match listener.accept().await {
            Ok(a) => a,
            Err(_) => {
                // out of file handles, say
                sleep(Duration::from_millis(100)).await;
                continue;
            }
        };
        let Ok(visitor) = visitors.clone().try_acquire_owned() else {
            continue;
        };
        let _ = stream.set_nodelay(true);
        let app = app.clone();
        tokio::spawn(async move {
            let _visitor = visitor;
            let service = hyper::service::service_fn(move |r: Request<hyper::body::Incoming>| {
                let mut r = r.map(Body::new);
                r.extensions_mut().insert(peer.ip());
                let mut app = app.clone();
                async move { tower_call(&mut app, r).await }
            });
            let _ = hyper::server::conn::http1::Builder::new()
                .timer(TokioTimer::new())
                .header_read_timeout(patience)
                .serve_connection(TokioIo::new(stream), service)
                .with_upgrades()
                .await;
        });
    }
}

async fn tower_call(
    app: &mut Router,
    r: Request<Body>,
) -> Result<Response, std::convert::Infallible> {
    hyper::service::Service::call(
        &hyper_util::service::TowerToHyperService::new(app.clone()),
        r,
    )
    .await
}

/// Takes the connection as a WebSocket, if there is room for it.
fn upgrade<F>(
    relay: &Arc<Relay>,
    ip: IpAddr,
    headers: &HeaderMap,
    ws: WebSocketUpgrade,
    then: impl FnOnce(WebSocket, Seat) -> F + Send + 'static,
) -> Response
where
    F: std::future::Future<Output = ()> + Send + 'static,
{
    match relay.seat(ip, headers) {
        Ok(seat) => ws
            .max_message_size(MAX_MESSAGE)
            .max_frame_size(MAX_MESSAGE)
            .on_upgrade(move |socket| then(socket, seat)),
        Err(code) => code.into_response(),
    }
}

async fn close(mut socket: WebSocket, code: u16, why: &'static str) {
    let frame = CloseFrame {
        code,
        reason: why.into(),
    };
    let _ = timeout(Duration::from_secs(5), async {
        let _ = socket.send(Message::Close(Some(frame))).await;
        // until the other side has it
        while let Some(Ok(_)) = socket.recv().await {}
    })
    .await;
}

async fn host(
    State(relay): State<Arc<Relay>>,
    Extension(ip): Extension<IpAddr>,
    headers: HeaderMap,
    ws: WebSocketUpgrade,
) -> Response {
    let r = relay.clone();
    upgrade(&relay, ip, &headers, ws, |socket, seat| async move {
        let _seat = seat;
        hosting(r, socket).await;
    })
}

async fn hosting(relay: Arc<Relay>, mut socket: WebSocket) {
    let key = match timeout(relay.limits.patience, socket.recv()).await {
        Ok(Some(Ok(Message::Binary(key)))) if key.len() == 32 => key,
        _ => return,
    };
    let name = room_of(&key);
    let (calls, mut called) = mpsc::channel(relay.limits.guests.max(1));
    let by = {
        let mut next = relay.next.lock().unwrap();
        *next += 1;
        *next
    };
    let full = {
        let mut rooms = relay.rooms.lock().unwrap();
        let full = rooms.len() >= relay.limits.rooms && !rooms.contains_key(&name);
        if !full {
            // a host that is back takes the place of its old connection,
            // and its guests still count
            let guests = rooms
                .get(&name)
                .map_or_else(Arc::default, |r| r.guests.clone());
            rooms.insert(name, Room { by, calls, guests });
        }
        full
    };
    if full {
        return close(socket, CLOSE_FULL, "too many sessions").await;
    }
    let mut replaced = false;
    if socket.send(Message::Text("ready".into())).await.is_ok() {
        let mut heard = Instant::now();
        // a page in the background can hardly speak by itself, but the
        // browser answers these
        let every = relay.limits.silence / 3;
        let mut ask = tokio::time::interval_at(Instant::now() + every, every);
        loop {
            tokio::select! {
                _ = ask.tick() => {
                    let ping = socket.send(Message::Ping(Vec::new().into()));
                    if !matches!(timeout(relay.limits.patience, ping).await, Ok(Ok(()))) {
                        break;
                    }
                }
                call = called.recv() => {
                    let Some(ticket) = call else {
                        replaced = true;
                        break;
                    };
                    let call = Message::Text(format!("guest {}", hex(&ticket)).into());
                    let sent = timeout(relay.limits.patience, socket.send(call)).await;
                    if !matches!(sent, Ok(Ok(()))) {
                        break;
                    }
                }
                m = socket.recv() => match m {
                    Some(Ok(Message::Close(_)) | Err(_)) | None => break,
                    Some(Ok(_)) => heard = Instant::now(),
                },
                _ = tokio::time::sleep_until(heard + relay.limits.silence) => break,
            }
        }
    }
    {
        let mut rooms = relay.rooms.lock().unwrap();
        if rooms.get(&name).is_some_and(|r| r.by == by) {
            rooms.remove(&name);
        }
    }
    if replaced {
        close(socket, CLOSE_REPLACED, "connected again").await;
    }
}

async fn accept(
    State(relay): State<Arc<Relay>>,
    Extension(ip): Extension<IpAddr>,
    Path(ticket): Path<String>,
    headers: HeaderMap,
    ws: WebSocketUpgrade,
) -> Response {
    let r = relay.clone();
    upgrade(&relay, ip, &headers, ws, |socket, seat| async move {
        let waiting = unhex(&ticket).and_then(|t| r.tickets.lock().unwrap().remove(&t));
        let left = match waiting {
            Some(guest) => guest.send((socket, seat)).err(),
            None => Some((socket, seat)),
        };
        if let Some((socket, _seat)) = left {
            close(socket, CLOSE_NOT_THERE, "the guest is gone").await;
        }
    })
}

async fn join(
    State(relay): State<Arc<Relay>>,
    Extension(ip): Extension<IpAddr>,
    Path(room): Path<String>,
    headers: HeaderMap,
    ws: WebSocketUpgrade,
) -> Response {
    let r = relay.clone();
    upgrade(&relay, ip, &headers, ws, |socket, seat| async move {
        let _seat = seat;
        joining(r, socket, unhex(&room)).await;
    })
}

/// Takes a ticket back that nobody used.
struct Ticket<'a>(&'a Relay, Name);

impl Drop for Ticket<'_> {
    fn drop(&mut self) {
        self.0.tickets.lock().unwrap().remove(&self.1);
    }
}

async fn joining(relay: Arc<Relay>, socket: WebSocket, room: Option<Name>) {
    let found = room.and_then(|name| {
        let rooms = relay.rooms.lock().unwrap();
        rooms
            .get(&name)
            .map(|r| (r.calls.clone(), r.guests.clone()))
    });
    let Some((calls, guests)) = found else {
        return close(socket, CLOSE_NOT_THERE, "no such session").await;
    };
    let Some(_guest) = Counted::below(guests, relay.limits.guests) else {
        return close(socket, CLOSE_FULL, "the session is full").await;
    };
    let mut name = [0u8; 16];
    getrandom::fill(&mut name).expect("the system has random numbers");
    let (tx, taken) = oneshot::channel();
    relay.tickets.lock().unwrap().insert(name, tx);
    let ticket = Ticket(&relay, name);
    let called = calls.try_send(name).is_ok();
    // or the room would outlive its host
    drop(calls);
    let host = match called {
        true => timeout(relay.limits.patience, taken).await,
        false => return close(socket, CLOSE_FULL, "the session is busy").await,
    };
    drop(ticket);
    let Ok(Ok((host, _seat))) = host else {
        return close(socket, CLOSE_NOT_THERE, "the session does not answer").await;
    };
    connect(socket, host, &relay.limits).await;
}

/// Passes on what each side sends until one of them closes.
async fn connect(a: WebSocket, b: WebSocket, limits: &Limits) {
    let ((a_out, a_in), (b_out, b_in)) = (a.split(), b.split());
    let there = pass(a_in, b_out, limits);
    let back = pass(b_in, a_out, limits);
    tokio::pin!(there, back);
    // the other direction ends with the answer to the goodbye
    let grace = Duration::from_secs(5);
    tokio::select! {
        _ = &mut there => { let _ = timeout(grace, back).await; }
        _ = &mut back => { let _ = timeout(grace, there).await; }
    }
}

async fn pass(
    mut from: futures_util::stream::SplitStream<WebSocket>,
    mut to: futures_util::stream::SplitSink<WebSocket, Message>,
    limits: &Limits,
) {
    // when what was sent so far may have arrived at this rate; a second's
    // worth may come at once
    let mut due = Instant::now();
    while let Ok(Some(Ok(m))) = timeout(limits.silence, from.next()).await {
        match m {
            Message::Binary(bytes) => {
                let now = Instant::now();
                let takes = bytes.len() as f64 / limits.rate.max(1) as f64;
                due = due.max(now) + Duration::from_secs_f64(takes);
                let ahead = due - now;
                if ahead > Duration::from_secs(1) {
                    sleep(ahead - Duration::from_secs(1)).await;
                }
                let sent = timeout(limits.silence, to.send(Message::Binary(bytes))).await;
                if !matches!(sent, Ok(Ok(()))) {
                    return;
                }
            }
            Message::Close(_) => break,
            _ => {}
        }
    }
    let _ = timeout(Duration::from_secs(5), to.close()).await;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_read_back() {
        let n = room_of(&[3; 32]);
        assert_eq!(unhex(&hex(&n)), Some(n));
        assert_ne!(n, room_of(&[4; 32]));
        for bad in ["", "zz", "+1+1+1+1+1+1+1+1+1+1+1+1+1+1+1+1", "é"] {
            assert_eq!(unhex(bad), None);
        }
    }

    #[test]
    fn a_customer_counts_once() {
        let same = |a: &str, b: &str| network(a.parse().unwrap()) == network(b.parse().unwrap());
        assert!(same("2001:db8:1:2:3::4", "2001:db8:1:2:5::6"));
        assert!(!same("2001:db8:1:2::1", "2001:db8:1:3::1"));
        assert!(same("::ffff:192.0.2.1", "192.0.2.1"));
        assert!(!same("192.0.2.1", "192.0.2.2"));
    }
}
