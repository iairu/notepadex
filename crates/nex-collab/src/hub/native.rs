//! The hub in the desktop app: a thread of its own, others that listen for
//! people, and one that greets each of them.

use super::{Conn, Control, Event, Invitations, Setup, State};
use crate::link;
use crate::members::Guard;
use crate::relay::{self, Registration, Relay};
use crate::secure::{self, Secret, Wire};
use crate::session::Ear;
use crate::wire::{ToHub, ToPeer};
use crate::{Through, Wake};
use std::net::{Ipv4Addr, Ipv6Addr, TcpListener};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::time::Duration;

/// The most connections not greeted yet.
const MAX_WAITING: usize = 16;

/// The person who shares holds this; dropping it ends the session.
pub struct Hub {
    events: mpsc::Sender<Event>,
    door: Arc<Door>,
    ids: Arc<AtomicUsize>,
    port: u16,
}

/// Tells the hub something from another thread.
#[derive(Clone)]
pub struct Line(mpsc::Sender<Event>);

impl Line {
    pub fn control(&self, c: Control) {
        let _ = self.0.send(Event::Control(c));
    }
}

/// What the listening threads share with the hub.
struct Door {
    invitations: Mutex<Invitations>,
    closed: AtomicBool,
    waiting: AtomicUsize,
}

impl Hub {
    /// Starts the hub, and the person who shares as its first participant:
    /// what the others send arrives in `out`.
    pub fn start(
        setup: Setup,
        out: mpsc::Sender<ToPeer>,
        ear: Ear,
        wake: Wake,
    ) -> std::io::Result<Hub> {
        let (listeners, port) = listen(setup.port, setup.channel.is_some())?;
        let door = Arc::new(Door {
            invitations: Mutex::new(Invitations::new(&setup)),
            closed: AtomicBool::new(false),
            waiting: AtomicUsize::new(0),
        });
        let (events, inbox) = mpsc::channel();
        let ids = Arc::new(AtomicUsize::new(1));
        for l in listeners {
            let (door, events, ids) = (door.clone(), events.clone(), ids.clone());
            std::thread::Builder::new()
                .name("collab-listen".into())
                .spawn(move || accept(l, door, events, ids))?;
        }
        let state = State::new(&setup, out, ear, wake);
        let shut = door.clone();
        std::thread::Builder::new()
            .name("collab-hub".into())
            .spawn(move || {
                run(state, inbox);
                shut.closed.store(true, Ordering::Relaxed);
            })?;
        Ok(Hub {
            events,
            door,
            ids,
            port,
        })
    }

    /// Where it listens.
    pub fn port(&self) -> u16 {
        self.port
    }

    /// Lets people in through a relay too, until what this returns is
    /// dropped. `tell` gets what comes of it.
    pub fn register(
        &self,
        relay: &Relay,
        key: [u8; 32],
        yields: Option<relay::Yields>,
        tell: impl Fn(Through) + Send + Sync + 'static,
    ) -> Registration {
        let (door, events, ids) = (self.door.clone(), self.events.clone(), self.ids.clone());
        relay::host(relay, key, yields, tell, move |pipe| {
            welcome(Wire::Relay(pipe), &door, &events, &ids);
        })
    }

    pub fn secret(&self) -> Secret {
        self.door.invitations.lock().unwrap().secrets[0]
    }

    /// How long the invitation still lets people in; None: for good.
    pub fn invitation_left(&self) -> Option<Duration> {
        self.door.invitations.lock().unwrap().left()
    }

    /// Makes the invitation worthless to anybody new. Those who are here
    /// stay, and can come back.
    pub fn new_secret(&self) {
        self.door.invitations.lock().unwrap().renew();
    }

    /// Has the invitation last its whole time from now on.
    pub fn extend_invitation(&self) {
        self.door.invitations.lock().unwrap().extend();
    }

    /// What people may come with now, after something changed in the
    /// channel.
    pub fn admit_with(&self, guard: &Guard) {
        self.door.invitations.lock().unwrap().passes = guard.passes();
    }

    pub fn control(&self, c: Control) {
        let _ = self.events.send(Event::Control(c));
    }

    pub fn line(&self) -> Line {
        Line(self.events.clone())
    }
}

impl Drop for Hub {
    fn drop(&mut self) {
        self.door.closed.store(true, Ordering::Relaxed);
        self.control(Control::Message(ToHub::Bye));
    }
}

fn listen(first: u16, insist: bool) -> std::io::Result<(Vec<TcpListener>, u16)> {
    let mut last = None;
    // the hub of a channel is looked for at this port: when another one on
    // this computer just closed, it is free in a moment
    let again = if insist { 4 } else { 0 };
    for (i, port) in std::iter::repeat_n(first, 1 + again).chain([0]).enumerate() {
        if i > 0 && port != 0 {
            std::thread::sleep(Duration::from_millis(40));
        }
        // On Linux and macOS the IPv6 listener takes IPv4 too, and the
        // second one finds the port taken; Windows needs both.
        let six = TcpListener::bind((Ipv6Addr::UNSPECIFIED, port));
        let port = six
            .as_ref()
            .ok()
            .and_then(|l| l.local_addr().ok())
            .map_or(port, |a| a.port());
        let four = TcpListener::bind((Ipv4Addr::UNSPECIFIED, port));
        if cfg!(windows) && port == first && four.is_err() {
            // another program has it
            last = four.err();
            continue;
        }
        match (six, four) {
            (Err(_), Err(e)) => last = Some(e),
            (six, four) => {
                let all: Vec<TcpListener> = [six, four].into_iter().flatten().collect();
                let port = all[0].local_addr()?.port();
                for l in &all {
                    l.set_nonblocking(true)?;
                }
                return Ok((all, port));
            }
        }
    }
    Err(last.unwrap_or_else(|| std::io::Error::other("no free port")))
}

fn accept(
    listener: TcpListener,
    door: Arc<Door>,
    events: mpsc::Sender<Event>,
    ids: Arc<AtomicUsize>,
) {
    while !door.closed.load(Ordering::Relaxed) {
        match listener.accept() {
            Ok((stream, _)) => {
                if stream.set_nonblocking(false).is_ok() {
                    welcome(Wire::Tcp(stream), &door, &events, &ids);
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                std::thread::sleep(Duration::from_millis(50));
            }
            Err(_) => std::thread::sleep(Duration::from_millis(200)),
        }
    }
}

/// Greets somebody on a thread of their own.
fn welcome(wire: Wire, door: &Arc<Door>, events: &mpsc::Sender<Event>, ids: &AtomicUsize) {
    if door.waiting.fetch_add(1, Ordering::Relaxed) >= MAX_WAITING {
        door.waiting.fetch_sub(1, Ordering::Relaxed);
        return;
    }
    let (theirs, events) = (door.clone(), events.clone());
    let id = ids.fetch_add(1, Ordering::Relaxed) as Conn;
    let started = std::thread::Builder::new()
        .name("collab-greet".into())
        .spawn(move || {
            let _ = greet(wire, id, &theirs, events);
            theirs.waiting.fetch_sub(1, Ordering::Relaxed);
        });
    if started.is_err() {
        door.waiting.fetch_sub(1, Ordering::Relaxed);
    }
}

fn greet(wire: Wire, id: Conn, door: &Door, events: mpsc::Sender<Event>) -> std::io::Result<()> {
    let secrets = door.invitations.lock().unwrap().all();
    let (which, halves) = secure::accept(wire, &secrets)?;
    let hash = halves.0.hash();
    // the hub hears of the connection before its first message
    let (ready, go) = mpsc::channel::<()>();
    let go = Mutex::new(Some(go));
    let to_hub = events.clone();
    let tx = link::start(
        halves,
        || ToPeer::Ping,
        move |m| {
            if let Some(go) = go.lock().unwrap().take() {
                let _ = go.recv();
            }
            let _ = to_hub.send(match m {
                Some(m) => Event::Message(id, m),
                None => Event::Gone(id),
            });
        },
    )?;
    let closed = door.invitations.lock().unwrap().closed(&secrets[which]);
    let _ = events.send(Event::Connected(id, tx, closed, hash));
    drop(ready);
    Ok(())
}

fn run(mut state: State, inbox: mpsc::Receiver<Event>) {
    loop {
        let on = match inbox.recv_timeout(Duration::from_secs(1)) {
            Ok(e) => state.event(e),
            Err(mpsc::RecvTimeoutError::Timeout) => state.event(Event::Tick),
            Err(mpsc::RecvTimeoutError::Disconnected) => false,
        };
        if !on {
            // the connections close when everything is sent
            return;
        }
    }
}
