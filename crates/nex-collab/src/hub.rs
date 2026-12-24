//! The hub: a thread in the NotepadEX of the person who shares. It gives
//! the participants their numbers, keeps the edits of each document in one
//! order and passes everything on.

use crate::link;
use crate::relay::{self, Registration, Relay};
use crate::secure::{self, Secret, Wire};
use crate::session::Ear;
use crate::wire::*;
use crate::{Through, Wake};
use std::collections::BTreeMap;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, TcpListener};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant};

/// The port tried first, so that a router can be set up for it by hand.
pub const PORT: u16 = 47831;
/// How long the place of somebody whose connection dropped is kept.
const AWAY: Duration = Duration::from_secs(180);
/// The most people in a session, and connections not greeted yet.
const MAX_PEOPLE: usize = 32;
const MAX_WAITING: usize = 16;
type Conn = u64;

/// What the person who shares asks of the hub.
pub enum Control {
    /// With its path in the shared folder, if it is one of its files.
    Share(DocState, Option<String>),
    Locate(DocId, String),
    Project(Option<ProjectInfo>),
    Answer(PersonId, u32, Answer),
    Unshare(DocId),
    Remove(PersonId),
    Message(ToHub),
    /// Tells everybody that they have this version of a document.
    Mark(DocId),
    /// Ends the session, with this for the others.
    End(&'static str),
}

/// What the others read when the session was ended.
pub const OVER: &str = "The session was ended by the person who shared.";
/// The same, when the members of a channel find each other elsewhere.
pub const MOVED: &str = "The channel moved.";
pub const REMOVED: &str = "The person who shares removed you from the session.";

/// How a hub is started.
pub struct Setup<'a> {
    /// The person who shares.
    pub name: &'a str,
    pub can_edit: bool,
    pub secret: Secret,
    /// The port tried first.
    pub port: u16,
    /// The hub of a channel, and the channel's seal.
    pub channel: Option<[u8; 16]>,
}

enum Event {
    Connected(Conn, mpsc::Sender<ToPeer>, bool),
    Message(Conn, ToHub),
    Gone(Conn),
    Control(Control),
}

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
    /// The invitations taken, the newest first. The others only let
    /// people in who were here before.
    secrets: Mutex<Vec<Secret>>,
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
            secrets: Mutex::new(vec![setup.secret]),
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
        let host = Member {
            info: PersonInfo {
                id: HOST,
                name: clean_name(setup.name, "Host"),
                host: true,
                away: false,
            },
            token: secure::random(),
            conn: Some((0, out)),
            left_at: None,
            cursor: (None, Vec::new()),
            protocol: PROTOCOL,
            call: None,
            posting: None,
            voice: Allowance::new(),
        };
        let state = State {
            can_edit: setup.can_edit,
            channel: setup.channel,
            reach: Vec::new(),
            ear,
            project: None,
            members: BTreeMap::from([(HOST, host)]),
            next: HOST + 1,
            docs: BTreeMap::new(),
            waiting: BTreeMap::new(),
            wake,
        };
        let shut = door.clone();
        std::thread::Builder::new()
            .name("collab-hub".into())
            .spawn(move || {
                state.run(inbox);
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
        self.door.secrets.lock().unwrap()[0]
    }

    /// Makes the invitation worthless to anybody new. Those who are here
    /// stay, and can come back.
    pub fn new_secret(&self) {
        let mut s = self.door.secrets.lock().unwrap();
        s.insert(0, secure::random());
        s.truncate(8);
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
    let secrets = door.secrets.lock().unwrap().clone();
    let (which, halves) = secure::accept(wire, &secrets)?;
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
    let _ = events.send(Event::Connected(id, tx, which == 0));
    drop(ready);
    Ok(())
}

struct Member {
    info: PersonInfo,
    token: [u8; 16],
    conn: Option<(Conn, mpsc::Sender<ToPeer>)>,
    left_at: Option<Instant>,
    cursor: (Option<DocId>, Vec<Sel>),
    protocol: u16,
    call: Option<CallInfo>,
    posting: Option<Posting>,
    voice: Allowance,
}

/// How many pieces of a voice a member may still send: 50 a second are
/// usual, and some more at once when they begin to speak.
struct Allowance {
    left: f32,
    since: Instant,
}

impl Allowance {
    const RATE: f32 = 70.0;
    const MOST: f32 = 150.0;

    fn new() -> Allowance {
        Allowance {
            left: Self::MOST,
            since: Instant::now(),
        }
    }

    fn take(&mut self) -> bool {
        let now = Instant::now();
        let more = (now - self.since).as_secs_f32() * Self::RATE;
        (self.left, self.since) = ((self.left + more).min(Self::MOST), now);
        let ok = self.left >= 1.0;
        if ok {
            self.left -= 1.0;
        }
        ok
    }
}

/// The largest piece of a voice, the notes a member may bring, and the
/// addresses of members that are kept.
const MAX_VOICE: usize = 1400;
const MAX_NOTES: usize = 8 << 20;
pub const MAX_REACH: usize = 48;

struct Doc {
    info: DocInfo,
    /// Where it is in the shared folder.
    path: Option<String>,
    /// It opens only for those who ask for it, not for everybody.
    quiet: bool,
    base: String,
    ops: Vec<Op>,
    version: BTreeMap<PersonId, u32>,
}

impl Doc {
    /// The document for somebody who has it up to `seen` (or not at all).
    fn state(&self, id: DocId, seen: Option<&Version>) -> DocState {
        let has = |op: &Op| {
            seen.is_some_and(|v| v.iter().any(|&(by, time)| by == op.by && time >= op.time))
        };
        DocState {
            id,
            info: self.info.clone(),
            base: seen.is_none().then(|| self.base.clone()),
            ops: self.ops.iter().filter(|op| !has(op)).cloned().collect(),
            version: self.version.iter().map(|(a, b)| (*a, *b)).collect(),
        }
    }
}

struct State {
    can_edit: bool,
    /// The seal of the channel this is the hub of.
    channel: Option<[u8; 16]>,
    reach: Vec<IpAddr>,
    /// Where the voices for the person who shares go.
    ear: Ear,
    project: Option<ProjectInfo>,
    members: BTreeMap<PersonId, Member>,
    next: PersonId,
    docs: BTreeMap<DocId, Doc>,
    /// Connected, but has not said Hello; whether the invitation is the
    /// one in force.
    waiting: BTreeMap<Conn, (mpsc::Sender<ToPeer>, bool, Instant)>,
    wake: Wake,
}

impl State {
    fn run(mut self, inbox: mpsc::Receiver<Event>) {
        loop {
            match inbox.recv_timeout(Duration::from_secs(1)) {
                Ok(Event::Connected(id, tx, current)) => {
                    self.waiting.insert(id, (tx, current, Instant::now()));
                }
                Ok(Event::Message(conn, m)) => self.message(conn, m),
                Ok(Event::Gone(conn)) => {
                    self.waiting.remove(&conn);
                    if let Some(id) = self.member_of(conn) {
                        if self.channel.is_some() {
                            // they come back as somebody new
                            self.leave(id);
                        } else {
                            self.away(id);
                        }
                    }
                }
                Ok(Event::Control(Control::Message(ToHub::Bye))) => {
                    self.others(HOST, &ToPeer::Ended(OVER.into()));
                    // the connections close when everything is sent
                    return;
                }
                Ok(Event::Control(Control::End(why))) => {
                    self.others(HOST, &ToPeer::Ended(why.into()));
                    return;
                }
                Ok(Event::Control(c)) => self.control(c),
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(mpsc::RecvTimeoutError::Disconnected) => return,
            }
            self.forget_the_lost();
        }
    }

    fn member_of(&self, conn: Conn) -> Option<PersonId> {
        self.members
            .iter()
            .find(|(_, m)| m.conn.as_ref().is_some_and(|c| c.0 == conn))
            .map(|(id, _)| *id)
    }

    fn send(&self, to: PersonId, m: ToPeer) {
        if let Some((_, tx)) = self.members.get(&to).and_then(|m| m.conn.as_ref()) {
            let _ = tx.send(m);
            if to == HOST {
                (self.wake)();
            }
        }
    }

    fn others(&self, but: PersonId, m: &ToPeer) {
        for id in self.members.keys().filter(|id| **id != but) {
            self.send(*id, m.clone());
        }
    }

    /// The guests whose NotepadEX knows shared folders.
    fn with_folders(&self) -> impl Iterator<Item = PersonId> + '_ {
        self.members
            .iter()
            .filter(|(id, m)| **id != HOST && m.protocol >= WITH_FOLDERS)
            .map(|(id, _)| *id)
    }

    /// Sends a document, and before it where it is in the shared folder.
    /// An older NotepadEX would open every quiet one: it gets none.
    fn open(&self, to: PersonId, id: DocId, doc: &Doc, seen: Option<&Version>) {
        let knows = self
            .members
            .get(&to)
            .is_some_and(|m| m.protocol >= WITH_FOLDERS);
        match &doc.path {
            Some(path) if knows => self.send(to, ToPeer::Located(id, path.clone(), doc.quiet)),
            _ if doc.quiet => return,
            _ => {}
        }
        self.send(to, ToPeer::Opened(doc.state(id, seen)));
    }

    fn away(&mut self, id: PersonId) {
        let Some(m) = self.members.get_mut(&id) else {
            return;
        };
        m.conn = None;
        m.left_at = Some(Instant::now());
        m.info.away = true;
        let called = m.call.take().is_some();
        m.cursor = (None, Vec::new());
        let info = m.info.clone();
        self.others(id, &ToPeer::Person(info));
        self.others(id, &ToPeer::Cursor(id, None, Vec::new()));
        if called {
            self.to_callers(id, &ToPeer::Call(id, None));
        }
    }

    /// Sends to everybody else whose NotepadEX knows calls.
    fn to_callers(&self, but: PersonId, m: &ToPeer) {
        for (id, member) in &self.members {
            if *id != but && member.protocol >= WITH_CALLS {
                self.send(*id, m.clone());
            }
        }
    }

    /// Passes a piece of a voice on to those in the call.
    fn voice(&mut self, from: PersonId, piece: Vec<u8>) {
        let Some(m) = self.members.get_mut(&from) else {
            return;
        };
        if m.call.is_none() || piece.len() > MAX_VOICE || !m.voice.take() {
            return;
        }
        for (id, m) in &self.members {
            let hears = m.call.is_some_and(|c| !c.deafened);
            if *id == from || !hears {
                continue;
            }
            if *id == HOST {
                self.ear.hear(from, piece.clone());
            } else if let Some((_, tx)) = &m.conn {
                let _ = tx.send(ToPeer::Voice(from, piece.clone()));
            }
        }
    }

    /// What only the members of a channel send. False when it is wrong.
    fn channel(&mut self, id: PersonId, m: ToHub) -> bool {
        let Some(seal) = self.channel else {
            return true;
        };
        match m {
            ToHub::Post(p) => {
                let p = p.filter(|p| p.invitation.len() <= 4096).map(|p| Posting {
                    about: clean_name(&p.about, "Shared documents"),
                    ..p
                });
                if let Some(m) = self.members.get_mut(&id) {
                    m.posting = p.clone();
                }
                self.to_callers(id, &ToPeer::Posted(id, p));
            }
            ToHub::Bring(notes) => {
                let texts = notes.marks.iter().filter_map(|m| m.text.as_ref());
                let size = notes.text.len() + texts.map(String::len).sum::<usize>();
                if size + notes.marks.len() * 16 > MAX_NOTES {
                    return false;
                }
                self.send(HOST, ToPeer::Brought(id, notes));
            }
            ToHub::Reach(new) => {
                // the newest first
                let old = std::mem::take(&mut self.reach);
                for ip in new.into_iter().take(8).chain(old) {
                    if !self.reach.contains(&ip) {
                        self.reach.push(ip);
                    }
                }
                self.reach.truncate(MAX_REACH);
                let reach = ToPeer::Reach(self.reach.clone());
                self.others(0, &reach);
            }
            ToHub::Rekey(token, who, keys) => {
                if crate::channel::seal(&token) != seal {
                    return false;
                }
                if who != HOST {
                    self.send(who, ToPeer::Ended(REMOVED.into()));
                    self.leave(who);
                }
                // the one who is the hub and sent away is told last: the
                // others are gone by then
                for to in self.members.keys().filter(|to| **to != who) {
                    self.send(*to, ToPeer::Rekeyed(keys.clone()));
                }
                if who == HOST {
                    self.send(HOST, ToPeer::Ended(REMOVED.into()));
                }
            }
            _ => {}
        }
        true
    }

    fn leave(&mut self, id: PersonId) {
        if self.members.remove(&id).is_some() {
            self.others(id, &ToPeer::Left(id));
        }
    }

    fn forget_the_lost(&mut self) {
        let lost: Vec<PersonId> = self
            .members
            .iter()
            .filter(|(_, m)| m.left_at.is_some_and(|t| t.elapsed() > AWAY))
            .map(|(id, _)| *id)
            .collect();
        for id in lost {
            self.leave(id);
        }
        self.waiting
            .retain(|_, w| w.2.elapsed() < Duration::from_secs(10));
    }

    fn control(&mut self, c: Control) {
        match c {
            Control::Share(d, path) => {
                let doc = Doc {
                    info: d.info,
                    quiet: path.is_some(),
                    path,
                    base: d.base.unwrap_or_default(),
                    ops: d.ops,
                    version: BTreeMap::new(),
                };
                for to in self.members.keys().filter(|to| **to != HOST) {
                    self.open(*to, d.id, &doc, None);
                }
                self.docs.insert(d.id, doc);
            }
            Control::Locate(id, path) => {
                let Some(doc) = self.docs.get_mut(&id) else {
                    return;
                };
                doc.path = Some(path.clone());
                let quiet = doc.quiet;
                for to in self.with_folders() {
                    self.send(to, ToPeer::Located(id, path.clone(), quiet));
                }
            }
            Control::Project(p) => {
                self.project = p;
                for to in self.with_folders() {
                    self.send(to, ToPeer::Project(self.project.clone()));
                }
            }
            Control::Answer(to, n, answer) => self.send(to, ToPeer::Answer(n, answer)),
            Control::Unshare(id) => {
                self.docs.remove(&id);
                self.others(HOST, &ToPeer::Closed(id));
            }
            Control::Remove(id) if id != HOST => {
                self.send(id, ToPeer::Ended(REMOVED.into()));
                self.leave(id);
            }
            Control::Remove(_) => {}
            Control::Mark(id) => {
                if let Some(d) = self.docs.get(&id) {
                    let version = d.version.iter().map(|(a, b)| (*a, *b)).collect();
                    self.to_callers(0, &ToPeer::Marked(id, version));
                }
            }
            Control::End(_) => {}
            Control::Message(m) => self.message(0, m),
        }
    }

    fn message(&mut self, conn: Conn, m: ToHub) {
        if let ToHub::Hello {
            protocol,
            name,
            resume,
        } = m
        {
            self.hello(conn, protocol, &name, resume);
            return;
        }
        let Some(id) = self.member_of(conn) else {
            return;
        };
        match m {
            ToHub::Op(doc, op) => {
                if !self.take_op(id, doc, &op) {
                    let over = "NotepadEX could not make sense of what it was sent.";
                    self.send(id, ToPeer::Ended(over.into()));
                    self.leave(id);
                }
            }
            ToHub::Cursor(doc, mut sels) => {
                sels.truncate(256);
                self.others(id, &ToPeer::Cursor(id, doc, sels.clone()));
                if let Some(m) = self.members.get_mut(&id) {
                    m.cursor = (doc, sels);
                }
            }
            ToHub::Bye => self.leave(id),
            ToHub::Ask(n, ask) => {
                let why = match &ask {
                    _ if id == HOST => return,
                    Ask::Close(_) | Ask::StopSearch => None,
                    _ if self.project.is_none() => Some("No folder is shared any more."),
                    Ask::Save(_) if !self.can_edit => Some("You can only watch."),
                    _ => None,
                };
                match why {
                    Some(why) => self.send(id, ToPeer::Answer(n, Answer::Failed(why.into()))),
                    None => self.send(HOST, ToPeer::Asked(id, n, ask)),
                }
            }
            ToHub::Call(call) => {
                if let Some(m) = self.members.get_mut(&id) {
                    m.call = call;
                }
                self.to_callers(id, &ToPeer::Call(id, call));
            }
            ToHub::Voice(piece) => self.voice(id, piece),
            ToHub::Ping | ToHub::Hello { .. } => {}
            m => {
                if !self.channel(id, m) {
                    let over = "NotepadEX could not make sense of what it was sent.";
                    self.send(id, ToPeer::Ended(over.into()));
                    self.leave(id);
                }
            }
        }
    }

    /// Keeps and passes on an edit. False when it cannot be one.
    fn take_op(&mut self, from: PersonId, id: DocId, op: &Op) -> bool {
        // a document that was closed in the meantime
        let Some(doc) = self.docs.get_mut(&id) else {
            return true;
        };
        if op.by != from || !(self.can_edit || from == HOST) {
            return false;
        }
        let last = doc.version.get(&from).copied().unwrap_or(0);
        if op.time <= last {
            // sent again after a reconnection
            return true;
        }
        // nobody can have seen what the hub has not; 0 is the shared text
        let known = op.version.iter().all(|&(by, time)| match by {
            0 => time <= 1,
            _ => doc.version.get(&by).is_some_and(|t| *t >= time),
        });
        let text: usize = op.edits.iter().map(|e| e.2.len()).sum();
        if !known || !op.well_formed() || op.time > u32::MAX / 2 || text > crate::MAX_TEXT {
            return false;
        }
        doc.version.insert(from, op.time);
        doc.ops.push(op.clone());
        self.others(from, &ToPeer::Op(id, op.clone()));
        true
    }

    fn hello(&mut self, conn: Conn, protocol: u16, name: &str, resume: Option<Resume>) {
        let Some((tx, current, _)) = self.waiting.remove(&conn) else {
            return;
        };
        let refuse = |why: &str| {
            let _ = tx.send(ToPeer::Ended(why.into()));
        };
        if !(OLDEST..=PROTOCOL).contains(&protocol) {
            return refuse(
                "The other NotepadEX is another version: update both to the latest one.",
            );
        }
        let back = resume.as_ref().and_then(|r| {
            self.members
                .iter()
                .find(|(id, m)| **id != HOST && m.token == r.token)
                .map(|(id, _)| *id)
        });
        let id = match back {
            Some(id) => id,
            None if resume.is_some() => {
                return refuse("You were away for too long. Join again with the invitation.")
            }
            None if !current => return refuse("This invitation is no longer valid."),
            None if self.members.len() >= MAX_PEOPLE => return refuse("The session is full."),
            None => {
                let id = self.next;
                self.next += 1;
                id
            }
        };
        let info = PersonInfo {
            id,
            name: clean_name(name, "Guest"),
            host: false,
            away: false,
        };
        let token = match self.members.get(&id) {
            Some(m) => m.token,
            None => secure::random(),
        };
        // an old connection of theirs ends here
        let member = Member {
            info: info.clone(),
            token,
            conn: Some((conn, tx)),
            left_at: None,
            cursor: (None, Vec::new()),
            protocol,
            call: None,
            posting: None,
            voice: Allowance::new(),
        };
        self.members.insert(id, member);
        self.send(
            id,
            ToPeer::Welcome {
                you: id,
                token,
                can_edit: self.can_edit,
                people: self
                    .members
                    .values()
                    .filter(|m| m.info.id != id)
                    .map(|m| m.info.clone())
                    .collect(),
                docs: self
                    .docs
                    .iter()
                    .filter(|(_, d)| !d.quiet || protocol >= WITH_FOLDERS)
                    .map(|(id, _)| *id)
                    .collect(),
            },
        );
        if protocol >= WITH_FOLDERS {
            self.send(id, ToPeer::Project(self.project.clone()));
        }
        for (doc, d) in &self.docs {
            let seen = resume
                .as_ref()
                .and_then(|r| r.docs.iter().find(|(i, _)| i == doc))
                .map(|(_, v)| v);
            self.open(id, *doc, d, seen);
        }
        for (other, m) in &self.members {
            if *other != id && m.cursor.0.is_some() {
                self.send(id, ToPeer::Cursor(*other, m.cursor.0, m.cursor.1.clone()));
            }
        }
        if protocol >= WITH_CALLS {
            for (other, m) in self.members.iter().filter(|(other, _)| **other != id) {
                if m.call.is_some() {
                    self.send(id, ToPeer::Call(*other, m.call));
                }
                if m.posting.is_some() {
                    self.send(id, ToPeer::Posted(*other, m.posting.clone()));
                }
            }
        }
        self.others(id, &ToPeer::Person(info));
    }
}
