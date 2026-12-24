//! The hub in the web app: without a thread, it works whenever something
//! arrives. A page cannot listen for people, so all of them come through
//! the relay.

use super::{Conn, Control, Event, Setup, State};
use crate::relay::{self, Out, Registration, Relay};
use crate::secure::{self, Secret};
use crate::session::Ear;
use crate::wire::{ToHub, ToPeer};
use crate::{Through, Wake};
use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};
use std::sync::mpsc;
use std::time::Duration;

/// The way to a participant: the one who shares is in this page.
pub enum Peer {
    Here(mpsc::Sender<ToPeer>),
    There(Out<ToPeer>),
}

impl From<mpsc::Sender<ToPeer>> for Peer {
    fn from(here: mpsc::Sender<ToPeer>) -> Peer {
        Peer::Here(here)
    }
}

impl Peer {
    pub fn send(&self, m: ToPeer) -> std::io::Result<()> {
        match self {
            Peer::Here(tx) => tx
                .send(m)
                .map_err(|_| std::io::ErrorKind::ConnectionReset.into()),
            Peer::There(out) => out.send(m),
        }
    }
}

/// What the connections share with the hub.
pub struct Core {
    /// None once the session is over.
    state: RefCell<Option<State>>,
    /// The invitations taken, the newest first.
    secrets: RefCell<Vec<Secret>>,
    ids: Cell<Conn>,
}

impl Core {
    fn event(&self, e: Event) {
        let mut state = self.state.borrow_mut();
        if state.as_mut().is_some_and(|s| !s.event(e)) {
            // the connections close when everything is sent
            *state = None;
        }
    }

    pub fn secrets(&self) -> Vec<Secret> {
        self.secrets.borrow().clone()
    }

    /// Somebody with the invitation is there; `current` when it is the one
    /// in force. Returns their number.
    pub fn connected(&self, out: Out<ToPeer>, current: bool) -> u64 {
        let id = self.ids.get();
        self.ids.set(id + 1);
        self.event(Event::Connected(id, Peer::There(out), current));
        id
    }

    pub fn message(&self, id: u64, m: ToHub) {
        self.event(Event::Message(id, m));
    }

    pub fn gone(&self, id: u64) {
        self.event(Event::Gone(id));
    }
}

/// The person who shares holds this; dropping it ends the session.
pub struct Hub {
    core: Rc<Core>,
}

impl Hub {
    pub fn start(
        setup: Setup,
        out: mpsc::Sender<ToPeer>,
        ear: Ear,
        wake: Wake,
    ) -> std::io::Result<Hub> {
        let core = Rc::new(Core {
            state: RefCell::new(Some(State::new(&setup, out, ear, wake))),
            secrets: RefCell::new(vec![setup.secret]),
            ids: Cell::new(1),
        });
        let theirs: Weak<Core> = Rc::downgrade(&core);
        wasm_bindgen_futures::spawn_local(async move {
            loop {
                gloo_timers::future::sleep(Duration::from_secs(5)).await;
                let Some(core) = theirs.upgrade() else {
                    return;
                };
                core.event(Event::Tick);
            }
        });
        Ok(Hub { core })
    }

    /// Lets people in through a relay, until what this returns is dropped.
    /// `tell` gets what comes of it.
    pub fn register(
        &self,
        relay: &Relay,
        key: [u8; 32],
        _: Option<relay::Yields>,
        tell: impl Fn(Through) + 'static,
    ) -> Registration {
        relay::host(relay, key, tell, Rc::downgrade(&self.core))
    }

    /// It listens at none.
    pub fn port(&self) -> u16 {
        0
    }

    pub fn secret(&self) -> Secret {
        self.core.secrets.borrow()[0]
    }

    /// Makes the invitation worthless to anybody new. Those who are here
    /// stay, and can come back.
    pub fn new_secret(&self) {
        let mut s = self.core.secrets.borrow_mut();
        s.insert(0, secure::random());
        s.truncate(8);
    }

    pub fn control(&self, c: Control) {
        self.core.event(Event::Control(c));
    }
}

impl Drop for Hub {
    fn drop(&mut self) {
        self.control(Control::Message(ToHub::Bye));
    }
}
