//! A session as one participant sees it: the shared documents, the people
//! in it and the way to the hub. The person who shares has one too, with
//! the hub in the same process.

use crate::hub::{Control, Hub, HOST};
use crate::reach::{self, Internet, Opening};
use crate::shared::{Damaged, Shared};
use crate::wire::*;
use crate::{link, secure, Invite, Wake};
use nex_core::Document;
use std::collections::BTreeMap;
use std::net::TcpStream;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant};

/// How long somebody whose connection dropped tries to get back.
const RETRY: Duration = Duration::from_secs(170);

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum State {
    /// Joining for the first time.
    Connecting,
    Live,
    /// The connection dropped; editing goes on.
    Reconnecting,
    /// Over, and why.
    Ended(String),
}

/// How a session is shared.
#[derive(Debug, Clone)]
pub struct Options {
    /// The name the others see.
    pub name: String,
    /// The others can edit, not only watch.
    pub can_edit: bool,
    /// Ask the router to let people on the internet in.
    pub internet: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Person {
    pub info: PersonInfo,
    /// The document they are in, and their selections there.
    pub doc: Option<DocId>,
    pub sels: Vec<Sel>,
}

/// What happened since the last [`Session::poll`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    /// A document is there to be opened ([`Session::open`]).
    Opened(DocId),
    /// A document is no longer shared.
    Closed(DocId),
    Joined(String),
    Left(String),
    /// The session is live (again).
    Connected,
    Lost,
    Ended(String),
}

enum Net {
    Up(mpsc::Sender<ToHub>),
    Message(ToPeer),
    Down,
    Failed(String),
}

enum Side {
    Host {
        hub: Hub,
        inbox: mpsc::Receiver<ToPeer>,
        internet: Arc<Mutex<Internet>>,
        _opening: Option<Opening>,
    },
    Guest {
        invite: Invite,
        net: mpsc::Receiver<Net>,
        out: Option<mpsc::Sender<ToHub>>,
        /// Tells the connecting threads that nobody waits for them.
        cancel: Arc<AtomicBool>,
        token: Option<[u8; 16]>,
    },
    Over,
}

pub struct Session {
    side: Side,
    pub state: State,
    pub me: PersonId,
    pub name: String,
    pub can_edit: bool,
    pub people: BTreeMap<PersonId, Person>,
    pub docs: BTreeMap<DocId, Shared>,
    next_doc: DocId,
    cursor: (Option<DocId>, Vec<Sel>),
    wake: Wake,
}

impl Session {
    /// Starts sharing; the documents follow with [`Session::share`].
    pub fn host(options: &Options, wake: Wake) -> std::io::Result<Session> {
        let (out, inbox) = mpsc::channel();
        let hub = Hub::start(&options.name, options.can_edit, out, wake.clone())?;
        let internet = Arc::new(Mutex::new(Internet::Off));
        let opening = options.internet.then(|| {
            *internet.lock().unwrap() = Internet::Asking;
            let (told, wake) = (internet.clone(), wake.clone());
            reach::open(hub.port, move |i| {
                *told.lock().unwrap() = i;
                wake();
            })
        });
        Ok(Session {
            side: Side::Host {
                hub,
                inbox,
                internet,
                _opening: opening,
            },
            state: State::Live,
            me: HOST,
            name: clean_name(&options.name, "Host"),
            can_edit: true,
            people: BTreeMap::new(),
            docs: BTreeMap::new(),
            next_doc: 1,
            cursor: (None, Vec::new()),
            wake,
        })
    }

    /// Joins the session of an invitation. It is live once
    /// [`Event::Connected`] arrives.
    pub fn join(invite: Invite, name: &str, wake: Wake) -> Session {
        let cancel = Arc::new(AtomicBool::new(false));
        let net = connect(
            invite.clone(),
            Duration::from_secs(12),
            cancel.clone(),
            wake.clone(),
        );
        Session {
            side: Side::Guest {
                invite,
                net,
                out: None,
                cancel,
                token: None,
            },
            state: State::Connecting,
            me: 0,
            name: clean_name(name, "Guest"),
            can_edit: false,
            people: BTreeMap::new(),
            docs: BTreeMap::new(),
            next_doc: 1,
            cursor: (None, Vec::new()),
            wake,
        }
    }

    pub fn is_host(&self) -> bool {
        matches!(self.side, Side::Host { .. })
    }

    pub fn is_over(&self) -> bool {
        matches!(self.state, State::Ended(_))
    }

    /// The invitation to give to others (only the one who shares has it).
    pub fn invite(&self) -> Option<Invite> {
        let Side::Host { hub, internet, .. } = &self.side else {
            return None;
        };
        let mut addresses: Vec<_> = reach::local_addresses()
            .into_iter()
            .map(|ip| (ip, hub.port))
            .collect();
        if let Internet::Open(a) = *internet.lock().unwrap() {
            addresses.push((a.ip(), a.port()));
        }
        Some(Invite {
            secret: hub.secret(),
            addresses,
        })
    }

    /// Whether people on the internet can join.
    pub fn internet(&self) -> Internet {
        match &self.side {
            Side::Host { internet, .. } => internet.lock().unwrap().clone(),
            _ => Internet::Off,
        }
    }

    pub fn port(&self) -> Option<u16> {
        match &self.side {
            Side::Host { hub, .. } => Some(hub.port),
            _ => None,
        }
    }

    // ----- the person who shares ------------------------------------------

    /// Shares a document with everybody in the session.
    pub fn share(&mut self, info: DocInfo, doc: &Document) -> Option<DocId> {
        let Side::Host { hub, .. } = &self.side else {
            return None;
        };
        let id = self.next_doc;
        self.next_doc += 1;
        let base = doc.rope().to_string();
        let mut shared = Shared::new(id, info.clone(), self.me, &base);
        shared.attach(doc);
        hub.control(Control::Share(DocState {
            id,
            info,
            base: Some(base),
            ops: Vec::new(),
            version: Vec::new(),
        }));
        self.docs.insert(id, shared);
        Some(id)
    }

    pub fn unshare(&mut self, id: DocId) {
        if let Side::Host { hub, .. } = &self.side {
            hub.control(Control::Unshare(id));
            self.docs.remove(&id);
        }
    }

    /// Sends somebody away. The invitation changes with it, so that they
    /// cannot come back with the old one.
    pub fn remove(&mut self, id: PersonId) {
        if let Side::Host { hub, .. } = &self.side {
            hub.new_secret();
            hub.control(Control::Remove(id));
            self.people.remove(&id);
        }
    }

    // ----- everybody ------------------------------------------------------

    fn send(&self, m: ToHub) {
        match &self.side {
            Side::Host { hub, .. } => hub.control(Control::Message(m)),
            Side::Guest { out: Some(out), .. } if self.state == State::Live => {
                let _ = out.send(m);
            }
            _ => {}
        }
    }

    /// Leaves the session; for the one who shares, ends it for all.
    pub fn leave(&mut self) {
        match std::mem::replace(&mut self.side, Side::Over) {
            // dropping the hub says goodbye
            Side::Host { .. } | Side::Over => {}
            Side::Guest { out, cancel, .. } => {
                cancel.store(true, Ordering::Relaxed);
                if let Some(out) = out {
                    let _ = out.send(ToHub::Bye);
                }
            }
        }
        self.people.clear();
        if !self.is_over() {
            self.state = State::Ended(String::new());
        }
    }

    fn end(&mut self, why: String, events: &mut Vec<Event>) {
        self.state = State::Ended(why.clone());
        self.leave();
        events.push(Event::Ended(why));
    }

    /// Brings a shared document and the text everybody has together: call
    /// it for every open one before a frame draws it. True when `doc` was
    /// changed by others.
    pub fn sync(&mut self, id: DocId, doc: &mut Document) -> Result<bool, Damaged> {
        let can_edit = self.can_edit;
        let Some(shared) = self.docs.get_mut(&id) else {
            return Ok(false);
        };
        let (op, changed) = shared.sync(doc, can_edit)?;
        if let Some(op) = op {
            self.send(ToHub::Op(id, op));
        }
        Ok(changed)
    }

    /// Tells the others where one is: the document and the selections in
    /// it (byte offsets of anchor and caret, the main one first). Call it
    /// after [`Session::sync`]. True when it was moved here, and not
    /// only along with the text around it.
    pub fn set_cursor(&mut self, at: Option<(DocId, Vec<(usize, usize)>)>) -> bool {
        let moved = match (&at, self.cursor.0) {
            (Some((id, sels)), Some(old)) if *id == old => {
                let was = self.places(old, &self.cursor.1);
                !was.iter().eq(sels.iter().take(256))
            }
            (at, old) => at.is_some() || old.is_some(),
        };
        let cursor = match at {
            Some((id, sels)) => match self.docs.get(&id) {
                Some(d) => (
                    Some(id),
                    sels.iter().take(256).map(|&(a, c)| d.sel(a, c)).collect(),
                ),
                None => (None, Vec::new()),
            },
            None => (None, Vec::new()),
        };
        if cursor != self.cursor {
            self.cursor = cursor.clone();
            self.send(ToHub::Cursor(cursor.0, cursor.1));
        }
        moved
    }

    fn places(&self, id: DocId, sels: &[Sel]) -> Vec<(usize, usize)> {
        let Some(d) = self.docs.get(&id) else {
            return Vec::new();
        };
        sels.iter()
            .filter_map(|s| Some((d.offset(&s.anchor)?, d.offset(&s.caret)?)))
            .collect()
    }

    /// The selections of a person in document `id`: byte offsets of
    /// anchor and caret, the main one first.
    pub fn selections(&self, person: &Person, id: DocId) -> Vec<(usize, usize)> {
        if person.doc != Some(id) {
            return Vec::new();
        }
        self.places(id, &person.sels)
    }

    /// Takes in what arrived.
    pub fn poll(&mut self) -> Vec<Event> {
        let mut events = Vec::new();
        loop {
            let m = match &mut self.side {
                Side::Over => break,
                Side::Host { inbox, .. } => match inbox.try_recv() {
                    Ok(m) => m,
                    Err(mpsc::TryRecvError::Empty) => break,
                    Err(mpsc::TryRecvError::Disconnected) => {
                        self.end("Sharing stopped unexpectedly.".into(), &mut events);
                        break;
                    }
                },
                Side::Guest { net, .. } => match net.try_recv() {
                    Ok(Net::Message(m)) => m,
                    Ok(Net::Up(tx)) => {
                        self.up(tx);
                        continue;
                    }
                    Ok(Net::Failed(why)) => {
                        self.end(why, &mut events);
                        break;
                    }
                    Ok(Net::Down) | Err(mpsc::TryRecvError::Disconnected) => {
                        self.down(&mut events);
                        break;
                    }
                    Err(mpsc::TryRecvError::Empty) => break,
                },
            };
            self.message(m, &mut events);
        }
        events
    }

    fn up(&mut self, tx: mpsc::Sender<ToHub>) {
        let Side::Guest { out, token, .. } = &mut self.side else {
            return;
        };
        let _ = tx.send(ToHub::Hello {
            protocol: PROTOCOL,
            name: self.name.clone(),
            resume: token.map(|token| Resume {
                token,
                docs: self.docs.iter().map(|(id, d)| (*id, d.seen())).collect(),
            }),
        });
        *out = Some(tx);
    }

    fn down(&mut self, events: &mut Vec<Event>) {
        let Side::Guest {
            invite,
            net,
            out,
            cancel,
            token,
        } = &mut self.side
        else {
            return;
        };
        *out = None;
        if token.is_none() {
            return self.end("The connection was closed.".into(), events);
        }
        *net = connect(invite.clone(), RETRY, cancel.clone(), self.wake.clone());
        if self.state == State::Live {
            events.push(Event::Lost);
        }
        self.state = State::Reconnecting;
    }

    fn message(&mut self, m: ToPeer, events: &mut Vec<Event>) {
        match m {
            ToPeer::Welcome {
                you,
                token: mine,
                can_edit,
                people,
                docs,
            } => {
                self.me = you;
                self.can_edit = can_edit;
                if let Side::Guest { token, .. } = &mut self.side {
                    *token = Some(mine);
                }
                self.people = people
                    .into_iter()
                    .map(|info| {
                        let person = Person {
                            info,
                            doc: None,
                            sels: Vec::new(),
                        };
                        (person.info.id, person)
                    })
                    .collect();
                let gone: Vec<DocId> = self
                    .docs
                    .keys()
                    .filter(|id| !docs.contains(id))
                    .copied()
                    .collect();
                for id in gone {
                    self.docs.remove(&id);
                    events.push(Event::Closed(id));
                }
                self.state = State::Live;
                self.cursor = (None, Vec::new());
                events.push(Event::Connected);
            }
            ToPeer::Opened(d) => match (d.base, self.docs.get_mut(&d.id)) {
                (Some(base), _) => {
                    let info = DocInfo {
                        name: clean_file_name(&d.info.name),
                        ..d.info
                    };
                    let mut shared = Shared::new(d.id, info, self.me, &base);
                    d.ops.into_iter().for_each(|op| shared.receive(op));
                    if shared.sync_closed().is_err() {
                        return self.damaged(events);
                    }
                    self.docs.insert(d.id, shared);
                    events.push(Event::Opened(d.id));
                }
                // back after a lost connection: each side gets what it
                // missed
                (None, Some(shared)) => {
                    d.ops.into_iter().for_each(|op| shared.receive(op));
                    for op in shared.mine_since(&d.version) {
                        self.send(ToHub::Op(d.id, op));
                    }
                }
                (None, None) => {}
            },
            ToPeer::Closed(id) => {
                if self.docs.remove(&id).is_some() {
                    events.push(Event::Closed(id));
                }
            }
            ToPeer::Person(info) => {
                let new = !self.people.contains_key(&info.id);
                if new {
                    events.push(Event::Joined(info.name.clone()));
                }
                let p = self.people.entry(info.id).or_insert_with(|| Person {
                    info: info.clone(),
                    doc: None,
                    sels: Vec::new(),
                });
                p.info = info;
            }
            ToPeer::Left(id) => {
                if let Some(p) = self.people.remove(&id) {
                    events.push(Event::Left(p.info.name));
                }
            }
            ToPeer::Op(id, op) => {
                if let Some(d) = self.docs.get_mut(&id) {
                    d.receive(op);
                }
            }
            ToPeer::Cursor(id, doc, sels) => {
                if let Some(p) = self.people.get_mut(&id) {
                    (p.doc, p.sels) = (doc, sels);
                }
            }
            ToPeer::Ended(why) => self.end(why, events),
            ToPeer::Ping => {}
        }
    }

    /// The session cannot go on: somebody sent what does not fit.
    pub fn damaged(&mut self, events: &mut Vec<Event>) {
        self.end(
            "The session ended because of an edit that did not fit the document.".into(),
            events,
        );
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.leave();
    }
}

/// Connects in the background, trying again for `patience`.
fn connect(
    invite: Invite,
    patience: Duration,
    cancel: Arc<AtomicBool>,
    wake: Wake,
) -> mpsc::Receiver<Net> {
    let (tx, rx) = mpsc::channel();
    let _ = std::thread::Builder::new()
        .name("collab-connect".into())
        .spawn(move || {
            let start = Instant::now();
            let mut pause = Duration::from_millis(300);
            loop {
                let why = match dial(&invite) {
                    Ok(halves) => {
                        if cancel.load(Ordering::Relaxed) {
                            return;
                        }
                        // the way out is known before anything comes in
                        let (ready, go) = mpsc::channel::<()>();
                        let go = Mutex::new(Some(go));
                        let (events, woken) = (tx.clone(), wake.clone());
                        let link = link::start(
                            halves,
                            || ToHub::Ping,
                            move |m| {
                                if let Some(go) = go.lock().unwrap().take() {
                                    let _ = go.recv();
                                }
                                let _ = events.send(match m {
                                    Some(m) => Net::Message(m),
                                    None => Net::Down,
                                });
                                woken();
                            },
                        );
                        match link {
                            Ok(link) => {
                                let _ = tx.send(Net::Up(link));
                                drop(ready);
                                wake();
                                return;
                            }
                            Err(e) => e.to_string(),
                        }
                    }
                    Err(why) => why,
                };
                if cancel.load(Ordering::Relaxed) {
                    return;
                }
                if start.elapsed() + pause > patience {
                    let _ = tx.send(Net::Failed(why));
                    wake();
                    return;
                }
                std::thread::sleep(pause);
                pause = (pause * 2).min(Duration::from_secs(8));
            }
        });
    rx
}

/// Tries every address of the invitation at once; the first where the hub
/// answers wins.
fn dial(invite: &Invite) -> Result<secure::Halves, String> {
    let (tx, rx) = mpsc::channel();
    for to in invite.sockets() {
        let (tx, secret) = (tx.clone(), invite.secret);
        let _ = std::thread::Builder::new()
            .name("collab-dial".into())
            .spawn(move || {
                let timeout = Duration::from_secs(8);
                let connected = TcpStream::connect_timeout(&to, timeout)
                    .map_err(|_| false)
                    .and_then(|s| secure::connect(s, &secret).map_err(|_| true));
                let _ = tx.send(connected);
            });
    }
    drop(tx);
    let mut answered = false;
    for r in rx {
        match r {
            Ok(halves) => return Ok(halves),
            Err(a) => answered |= a,
        }
    }
    Err(if answered {
        "The invitation is no longer valid: ask for a new one."
    } else {
        "Nobody answers: the session may be over, or a firewall or router is in the way."
    }
    .into())
}
