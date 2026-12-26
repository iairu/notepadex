//! The way through a relay (relay.rs) in the web app, to join and to share:
//! the browser's WebSocket, without threads.

use crate::hub::Core;
use crate::secure::{self, Greeting, Opener, Sealer};
use crate::session::Net;
use crate::wire::{self, ToHub, ToPeer};
pub use crate::Relay;
use crate::{Invite, Through, Wake};
use futures_channel::mpsc as queue;
use futures_util::future::{select, Either};
use futures_util::{pin_mut, StreamExt};
use gloo_timers::future::sleep;
use serde::Serialize;
use std::cell::{Cell, RefCell};
use std::marker::PhantomData;
use std::rc::{Rc, Weak};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc};
use std::time::Duration;
use wasm_bindgen::prelude::*;
use web_sys::{BinaryType, CloseEvent, MessageEvent, WebSocket};

/// How long connecting, and each step of the greeting, may take.
const PATIENCE: Duration = Duration::from_secs(12);
/// A connection that says nothing for this long is gone (link.rs), in
/// milliseconds.
const SILENCE: f64 = 20_000.0;
/// The same for a page in the background: its timers, and those of a page
/// on the other side, may run only once a minute.
const SILENCE_BEHIND: f64 = 150_000.0;
/// A quiet connection says this often that it is there.
const PING: Duration = Duration::from_secs(5);
/// At least this long after the last message, the next one that arrives
/// is answered with a ping, in milliseconds: a page in the background has
/// no timers it could rely on, but what arrives wakes it.
const ANSWER: f64 = 4000.0;
/// The hub's own connection says this often that it is there: the relay
/// gives up on one that is quiet for a minute.
const HERE: Duration = Duration::from_secs(15);
/// The relay's reasons to close a connection (nex_relay).
const NOT_THERE: u16 = 4404;
const FULL: u16 = 4429;

enum Arrived {
    Open,
    Message(Vec<u8>),
    /// The relay itself says something.
    Text(String),
    Closed(u16),
}

/// A WebSocket whose events come out of a queue. Dropping it closes it.
struct Socket {
    ws: WebSocket,
    // the handlers live as long as it does
    _opened: Closure<dyn FnMut()>,
    _arrived: Closure<dyn FnMut(MessageEvent)>,
    _closed: Closure<dyn FnMut(CloseEvent)>,
}

impl Socket {
    fn open(address: &str) -> Result<(Socket, queue::UnboundedReceiver<Arrived>), JsValue> {
        let ws = WebSocket::new(address)?;
        ws.set_binary_type(BinaryType::Arraybuffer);
        let (tx, rx) = queue::unbounded();
        let (opened, arrived, closed) = (tx.clone(), tx.clone(), tx);
        let opened = Closure::<dyn FnMut()>::new(move || {
            let _ = opened.unbounded_send(Arrived::Open);
        });
        let arrived = Closure::<dyn FnMut(MessageEvent)>::new(move |e: MessageEvent| {
            if let Ok(b) = e.data().dyn_into::<js_sys::ArrayBuffer>() {
                let bytes = js_sys::Uint8Array::new(&b).to_vec();
                let _ = arrived.unbounded_send(Arrived::Message(bytes));
            } else if let Some(text) = e.data().as_string() {
                let _ = arrived.unbounded_send(Arrived::Text(text));
            }
        });
        let closed = Closure::<dyn FnMut(CloseEvent)>::new(move |e: CloseEvent| {
            let _ = closed.unbounded_send(Arrived::Closed(e.code()));
        });
        ws.set_onopen(Some(opened.as_ref().unchecked_ref()));
        ws.set_onmessage(Some(arrived.as_ref().unchecked_ref()));
        ws.set_onclose(Some(closed.as_ref().unchecked_ref()));
        let socket = Socket {
            ws,
            _opened: opened,
            _arrived: arrived,
            _closed: closed,
        };
        Ok((socket, rx))
    }
}

impl Drop for Socket {
    fn drop(&mut self) {
        self.ws.set_onopen(None);
        self.ws.set_onmessage(None);
        self.ws.set_onclose(None);
        let _ = self.ws.close();
    }
}

struct Way {
    ws: WebSocket,
    sealer: RefCell<Sealer>,
    sent: Cell<f64>,
}

impl Way {
    fn send<M: Serialize>(&self, m: &M) -> std::io::Result<()> {
        self.sent.set(js_sys::Date::now());
        self.sealer.borrow_mut().seal(&wire::encode(m), |frame| {
            self.ws
                .send_with_u8_array(frame)
                .map_err(|_| std::io::ErrorKind::ConnectionReset.into())
        })
    }
}

/// What one side sends with. Dropping it ends the connection; what was
/// sent still arrives.
pub struct Out<M = ToHub>(Rc<Way>, PhantomData<fn(M)>);

impl<M: Serialize> Out<M> {
    pub fn send(&self, m: M) -> std::io::Result<()> {
        self.0.send(&m)
    }
}

/// Sends too, while the connection is there.
pub struct Link(Weak<Way>);

impl Link {
    pub fn send(&self, m: ToHub) {
        if let Some(way) = self.0.upgrade() {
            let _ = way.send(&m);
        }
    }
}

impl Out {
    pub fn link(&self) -> Link {
        Link(Rc::downgrade(&self.0))
    }
}

impl<M> Drop for Out<M> {
    fn drop(&mut self) {
        let _ = self.0.ws.close();
    }
}

async fn next(rx: &mut queue::UnboundedReceiver<Arrived>, most: Duration) -> Option<Arrived> {
    let (arrived, late) = (rx.next(), sleep(most));
    pin_mut!(arrived, late);
    match select(arrived, late).await {
        Either::Left((m, _)) => m,
        Either::Right(_) => None,
    }
}

const NOBODY: &str = "The relay cannot be reached: check the internet connection.";
const REFUSED: &str = "The invitation is no longer valid: ask for a new one.";

fn reason(code: u16, otherwise: &str) -> String {
    match code {
        NOT_THERE => "Nobody answers: the session may be over.",
        FULL => "The session or the relay is full.",
        _ => otherwise,
    }
    .into()
}

/// Hands the messages that arrive to `take` until the connection ends, or
/// `take` returns false.
async fn listen<In, M>(
    rx: &mut queue::UnboundedReceiver<Arrived>,
    mut opener: Opener,
    way: &Way,
    ping: M,
    mut take: impl FnMut(In) -> bool,
) where
    In: for<'a> serde::Deserialize<'a>,
    M: Serialize,
{
    let mut heard = js_sys::Date::now();
    loop {
        match next(rx, PING).await {
            Some(Arrived::Message(frame)) => {
                heard = js_sys::Date::now();
                if heard - way.sent.get() > ANSWER {
                    let _ = way.send(&ping);
                }
                let message = match opener.open(&frame) {
                    Ok(Some(bytes)) => wire::decode(&bytes),
                    Ok(None) => continue,
                    Err(_) => None,
                };
                let Some(message) = message else {
                    return;
                };
                if !take(message) {
                    return;
                }
            }
            Some(Arrived::Closed(_)) => return,
            Some(_) => {}
            None => {
                let behind = web_sys::window()
                    .and_then(|w| w.document())
                    .is_some_and(|d| d.hidden());
                let most = if behind { SILENCE_BEHIND } else { SILENCE };
                let now = js_sys::Date::now();
                if now - heard > most {
                    return;
                }
                if now - way.sent.get() > ANSWER {
                    let _ = way.send(&ping);
                }
            }
        }
    }
}

type Connection = (Socket, queue::UnboundedReceiver<Arrived>, Sealer, Opener);

async fn greet(invite: &Invite) -> Result<Connection, String> {
    let Some(meeting) = &invite.meeting else {
        return Err(
            "The web app joins through a relay, and this invitation has none. Join with the \
             desktop app, or ask for an invitation with a relay."
                .into(),
        );
    };
    let (socket, mut rx) = Socket::open(&meeting.address()).map_err(|_| {
        format!(
            "The browser does not connect to the relay {}: it needs an address with HTTPS.",
            meeting.relay.name()
        )
    })?;
    match next(&mut rx, PATIENCE).await {
        Some(Arrived::Open) => {}
        Some(Arrived::Closed(code)) => return Err(reason(code, NOBODY)),
        _ => return Err(NOBODY.into()),
    }
    let (greeting, first) = Greeting::new(&invite.secret).map_err(|e| e.to_string())?;
    let _ = socket.ws.send_with_u8_array(&first);
    match next(&mut rx, PATIENCE).await {
        Some(Arrived::Message(m)) => {
            let (sealer, opener) = greeting.answered(&m).map_err(|_| REFUSED)?;
            Ok((socket, rx, sealer, opener))
        }
        Some(Arrived::Closed(code)) => Err(reason(code, REFUSED)),
        _ => Err("Nobody answers: the session may be over.".into()),
    }
}

/// Connects in the background, trying again for `patience`.
pub(crate) fn connect(
    invite: Invite,
    patience: Duration,
    cancel: Arc<AtomicBool>,
    voice: crate::session::VoiceLine,
    wake: Wake,
) -> mpsc::Receiver<Net> {
    let (tx, net) = mpsc::channel();
    wasm_bindgen_futures::spawn_local(async move {
        let start = js_sys::Date::now();
        let mut pause = Duration::from_millis(300);
        let connection = loop {
            let why = match greet(&invite).await {
                Ok(c) => break c,
                Err(why) => why,
            };
            if cancel.load(Ordering::Relaxed) {
                return;
            }
            let passed = js_sys::Date::now() - start;
            let pointless = invite.meeting.is_none();
            if pointless || passed + pause.as_millis() as f64 > patience.as_millis() as f64 {
                let _ = tx.send(Net::Failed(why));
                wake();
                return;
            }
            sleep(pause).await;
            pause = (pause * 2).min(Duration::from_secs(8));
        };
        if cancel.load(Ordering::Relaxed) {
            return;
        }
        let (socket, mut rx, sealer, opener) = connection;
        let way = Rc::new(Way {
            ws: socket.ws.clone(),
            sealer: RefCell::new(sealer),
            sent: Cell::new(js_sys::Date::now()),
        });
        if tx
            .send(Net::Up(Out(way.clone(), PhantomData), true, opener.hash()))
            .is_err()
        {
            return;
        }
        wake();
        let ear = voice.ear();
        listen(&mut rx, opener, &way, ToHub::Ping, |message| {
            let Some(message) = crate::session::past(&ear, message) else {
                return true;
            };
            let on = tx.send(Net::Message(message)).is_ok();
            wake();
            on
        })
        .await;
        let _ = tx.send(Net::Down);
        wake();
    });
    net
}

/// The hub's place at a relay; dropping it gives it up.
pub struct Registration {
    stop: Rc<Cell<bool>>,
    /// The connection to the relay that is there now.
    ws: Rc<RefCell<Option<WebSocket>>>,
}

impl Drop for Registration {
    fn drop(&mut self) {
        self.stop.set(true);
        if let Some(ws) = self.ws.borrow_mut().take() {
            let _ = ws.close();
        }
    }
}

/// Only the hub of a channel gives way to another one, and the web app has
/// no channels.
pub enum Yields {}

/// Waits at the relay for people who want in, connecting again whenever
/// the connection is lost.
pub fn host(
    relay: &Relay,
    key: [u8; 32],
    tell: impl Fn(Through) + 'static,
    core: Weak<Core>,
) -> Registration {
    let registration = Registration {
        stop: Rc::default(),
        ws: Rc::default(),
    };
    let (stop, ws, relay) = (
        registration.stop.clone(),
        registration.ws.clone(),
        relay.clone(),
    );
    wasm_bindgen_futures::spawn_local(async move {
        let mut pause = Duration::from_secs(1);
        while !stop.get() {
            let start = js_sys::Date::now();
            let why = attend(&relay, &key, &tell, &core, &ws).await;
            ws.borrow_mut().take();
            if stop.get() {
                return;
            }
            tell(Through::Closed(why));
            if js_sys::Date::now() - start > 60_000.0 {
                pause = Duration::from_secs(1);
            }
            sleep(pause).await;
            pause = (pause * 2).min(Duration::from_secs(30));
        }
    });
    registration
}

/// One connection of the hub to the relay; returns why it ended.
async fn attend(
    relay: &Relay,
    key: &[u8; 32],
    tell: &impl Fn(Through),
    core: &Weak<Core>,
    place: &RefCell<Option<WebSocket>>,
) -> String {
    let lost = || "the connection was lost".to_string();
    let Ok((socket, mut rx)) = Socket::open(&relay.at("host")) else {
        return "the browser needs an address with HTTPS".into();
    };
    *place.borrow_mut() = Some(socket.ws.clone());
    match next(&mut rx, PATIENCE).await {
        Some(Arrived::Open) => {}
        Some(Arrived::Closed(_)) => return "it cannot be reached".into(),
        _ => return "it does not answer".into(),
    }
    if socket.ws.send_with_u8_array(key).is_err() {
        return lost();
    }
    loop {
        match next(&mut rx, HERE).await {
            Some(Arrived::Text(text)) if text == "ready" => tell(Through::Open),
            Some(Arrived::Text(text)) => {
                let Some(ticket) = text.strip_prefix("guest ") else {
                    continue;
                };
                if ticket.bytes().all(|b| b.is_ascii_hexdigit()) {
                    let address = relay.at(&format!("accept/{ticket}"));
                    wasm_bindgen_futures::spawn_local(welcome(address, core.clone()));
                }
            }
            Some(Arrived::Closed(FULL)) => return "it has too many sessions".into(),
            Some(Arrived::Closed(_)) => return lost(),
            Some(_) => {}
            None => {
                if socket.ws.send_with_str("here").is_err() {
                    return lost();
                }
            }
        }
    }
}

/// Takes a guest at the relay, and passes on what they send until they
/// leave.
async fn welcome(address: String, core: Weak<Core>) {
    let Ok((socket, mut rx)) = Socket::open(&address) else {
        return;
    };
    let Some(Arrived::Open) = next(&mut rx, PATIENCE).await else {
        return;
    };
    let Some(Arrived::Message(greeting)) = next(&mut rx, PATIENCE).await else {
        return;
    };
    let Some(secrets) = core.upgrade().map(|c| c.secrets()) else {
        return;
    };
    let Ok((which, reply, (sealer, opener))) = secure::answer(&secrets, &greeting) else {
        return;
    };
    if socket.ws.send_with_u8_array(&reply).is_err() {
        return;
    }
    let way = Rc::new(Way {
        ws: socket.ws.clone(),
        sealer: RefCell::new(sealer),
        sent: Cell::new(js_sys::Date::now()),
    });
    let Some(id) = core.upgrade().map(|c| {
        let closed = c.closed(&secrets[which]);
        c.connected(Out(way.clone(), PhantomData), closed, opener.hash())
    }) else {
        return;
    };
    listen(&mut rx, opener, &way, ToPeer::Ping, |message| {
        let there = core.upgrade();
        if let Some(c) = &there {
            c.message(id, message);
        }
        there.is_some()
    })
    .await;
    if let Some(c) = core.upgrade() {
        c.gone(id);
    }
}
