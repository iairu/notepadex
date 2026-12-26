//! The hub in the web app: without a thread, it works whenever something
//! arrives. A page cannot listen for people, so all of them come through
//! the relay.

use super::{Closed, Conn, Control, Event, Invitations, Setup, State};
use crate::relay::{self, Out, Registration, Relay};
use crate::secure::Secret;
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
    invitations: RefCell<Invitations>,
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
        self.invitations.borrow().all()
    }

    /// Why this invitation lets nobody new in, if it does not.
    pub(crate) fn closed(&self, secret: &Secret) -> Closed {
        self.invitations.borrow().closed(secret)
    }

    /// Somebody with an invitation is there, and `closed` is why it lets
    /// nobody new in. Returns their number.
    pub(crate) fn connected(&self, out: Out<ToPeer>, closed: Closed, hash: [u8; 32]) -> u64 {
        let id = self.ids.get();
        self.ids.set(id + 1);
        self.event(Event::Connected(id, Peer::There(out), closed, hash));
        id
    }

    pub fn message(&self, id: u64, m: ToHub) {
        self.event(Event::Message(id, m));
    }

    pub fn gone(&self, id: u64) {
        self.event(Event::Gone(id));
    }
}

/// Tells the hub something, while it is there.
#[derive(Clone)]
pub struct Line(Weak<Core>);

impl Line {
    pub fn control(&self, c: Control) {
        if let Some(core) = self.0.upgrade() {
            core.event(Event::Control(c));
        }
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
            invitations: RefCell::new(Invitations::new(&setup)),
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
        self.core.invitations.borrow().secrets[0]
    }

    /// How long the invitation still lets people in; None: for good.
    pub fn invitation_left(&self) -> Option<Duration> {
        self.core.invitations.borrow().left()
    }

    /// Makes the invitation worthless to anybody new. Those who are here
    /// stay, and can come back.
    pub fn new_secret(&self) {
        self.core.invitations.borrow_mut().renew();
    }

    /// Has the invitation last its whole time from now on.
    pub fn extend_invitation(&self) {
        self.core.invitations.borrow_mut().extend();
    }

    pub fn line(&self) -> Line {
        Line(Rc::downgrade(&self.core))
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
