//! The way through a relay (relay.rs) in the web app: the browser's
//! WebSocket, without threads.

use crate::secure::{Greeting, Opener, Sealer};
use crate::session::Net;
use crate::wire::{self, ToHub};
use crate::{Invite, Wake};
use futures_channel::mpsc as queue;
use futures_util::future::{select, Either};
use futures_util::{pin_mut, StreamExt};
use gloo_timers::future::sleep;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc};
use std::time::Duration;
use wasm_bindgen::prelude::*;
use web_sys::{BinaryType, CloseEvent, MessageEvent, WebSocket};

/// How long connecting, and each step of the greeting, may take.
const PATIENCE: Duration = Duration::from_secs(12);
/// A connection that says nothing for this long is gone (link.rs).
const SILENCE: Duration = Duration::from_secs(20);
/// At least this long after the last message, the next one that arrives
/// is answered with a ping, in milliseconds. The hub is never quiet for
/// longer than it takes to miss us, and a page in the background has no
/// timers it could rely on.
const ANSWER: f64 = 4000.0;
/// The relay's reasons to close a connection (nex_relay).
const NOT_THERE: u16 = 4404;
const FULL: u16 = 4429;

enum Arrived {
    Open,
    Message(Vec<u8>),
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
    fn send(&self, m: &ToHub) -> std::io::Result<()> {
        self.sent.set(js_sys::Date::now());
        self.sealer.borrow_mut().seal(&wire::encode(m), |frame| {
            self.ws
                .send_with_u8_array(frame)
                .map_err(|_| std::io::ErrorKind::ConnectionReset.into())
        })
    }
}

/// What the session sends with. Dropping it ends the connection; what was
/// sent still arrives.
pub struct Out(Rc<Way>);

impl Out {
    pub fn send(&self, m: ToHub) -> std::io::Result<()> {
        self.0.send(&m)
    }
}

impl Drop for Out {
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
    _: crate::session::VoiceLine,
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
        let (socket, mut rx, sealer, mut opener) = connection;
        let way = Rc::new(Way {
            ws: socket.ws.clone(),
            sealer: RefCell::new(sealer),
            sent: Cell::new(js_sys::Date::now()),
        });
        if tx.send(Net::Up(Out(way.clone()), true)).is_err() {
            return;
        }
        wake();
        while let Some(Arrived::Message(frame)) = next(&mut rx, SILENCE).await {
            if js_sys::Date::now() - way.sent.get() > ANSWER {
                let _ = way.send(&ToHub::Ping);
            }
            let message = match opener.open(&frame) {
                Ok(Some(bytes)) => wire::decode(&bytes),
                Ok(None) => continue,
                Err(_) => None,
            };
            let Some(message) = message else {
                break;
            };
            if tx.send(Net::Message(message)).is_err() {
                return;
            }
            wake();
        }
        let _ = tx.send(Net::Down);
        wake();
    });
    net
}
