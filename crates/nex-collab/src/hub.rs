//! The hub: a thread in the NotepadEX of the person who shares. It gives
//! the participants their numbers, keeps the edits of each document in one
//! order and passes everything on. In the web app, which has no threads, it
//! works whenever something arrives ([`web`]).

#[cfg(not(target_arch = "wasm32"))]
mod native;
#[cfg(target_arch = "wasm32")]
mod web;

#[cfg(not(target_arch = "wasm32"))]
pub use native::{Hub, Line};
#[cfg(target_arch = "wasm32")]
pub use web::{Core, Hub};

use crate::secure::{self, Secret};
use crate::session::Ear;
use crate::wire::*;
use crate::Wake;
use std::collections::BTreeMap;
use std::net::IpAddr;
use std::sync::mpsc;
use std::time::Duration;
use web_time::{Instant, SystemTime};

/// The way to a participant. Dropping it closes the connection once
/// everything is sent.
#[cfg(not(target_arch = "wasm32"))]
type Peer = mpsc::Sender<ToPeer>;
#[cfg(target_arch = "wasm32")]
type Peer = web::Peer;

/// The port tried first, so that a router can be set up for it by hand.
pub const PORT: u16 = 47831;
/// How long the place of somebody whose connection dropped is kept.
const AWAY: Duration = Duration::from_secs(180);
/// The most people in a session, and connections not greeted yet.
const MAX_PEOPLE: usize = 32;
/// The most who wait to be let in at once, and for how long.
const MAX_KNOCKS: usize = 8;
const KNOCK: Duration = Duration::from_secs(600);
/// How many invitations are remembered, for those who came with one and
/// lose their connection.
const MAX_SECRETS: usize = 64;
type Conn = u64;

/// What the person who shares asks of the hub.
pub enum Control {
    /// With its path in the shared folder, if it is one of its files.
    Share(DocState, Option<String>),
    Locate(DocId, String),
    Project(Option<ProjectInfo>),
    Answer(PersonId, u32, Answer),
    /// A terminal is shared, changed its size or who may type in it, or is
    /// no longer shared.
    Terminal(Option<TerminalInfo>),
    /// What is on terminal so-and-so, for somebody who watches it now, or
    /// for all who do.
    Screen(u32, Option<PersonId>, Vec<u8>),
    /// What it writes.
    Output(u32, Vec<u8>),
    Unshare(DocId),
    Remove(PersonId),
    /// Lets in somebody who waits for it, or sends them away.
    Admit(KnockId, bool),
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
pub const DECLINED: &str = "The person who shares did not let you in.";

const FULL: &str = "The session is full.";

/// How a hub is started.
pub struct Setup<'a> {
    /// The person who shares.
    pub name: &'a str,
    pub can_edit: bool,
    pub secret: Secret,
    /// How long the invitation lets people in; None: for good.
    pub lifetime: Option<Duration>,
    /// The port tried first.
    pub port: u16,
    /// The hub of a channel, and the channel's seal.
    pub channel: Option<[u8; 16]>,
}

/// The invitations made so far.
struct Invitations {
    /// The newest first. The others only let people in who were here
    /// before.
    secrets: Vec<Secret>,
    lifetime: Option<Duration>,
    /// When the newest one stops letting anybody new in. By the clock on
    /// the wall, which goes on while the computer sleeps.
    until: Option<SystemTime>,
}

impl Invitations {
    fn new(setup: &Setup) -> Invitations {
        let mut all = Invitations {
            secrets: vec![setup.secret],
            lifetime: setup.lifetime,
            until: None,
        };
        all.extend();
        all
    }

    fn extend(&mut self) {
        self.until = self.lifetime.map(|l| SystemTime::now() + l);
    }

    /// How long it still lets people in; None: for good.
    fn left(&self) -> Option<Duration> {
        let left = |t: SystemTime| t.duration_since(SystemTime::now()).unwrap_or_default();
        self.until.map(left)
    }

    fn expired(&self) -> bool {
        self.left().is_some_and(|l| l.is_zero())
    }

    /// Makes the ones so far worthless to anybody new. Those who are here
    /// stay, and can come back.
    fn renew(&mut self) {
        self.secrets.insert(0, secure::random());
        self.secrets.truncate(MAX_SECRETS);
        self.extend();
    }

    /// Why this invitation lets nobody new in, if it does not. (Asked by
    /// the secret: a newer one may have come during the handshake.)
    fn closed(&self, secret: &Secret) -> Closed {
        if self.secrets[0] != *secret {
            Some("This invitation is no longer valid: ask for a new one.")
        } else if self.expired() {
            Some("This invitation has expired: ask for a new one.")
        } else {
            None
        }
    }
}

/// Why an invitation lets nobody new in, or None when it does.
type Closed = Option<&'static str>;

/// Somebody who waits to be let in. Until then they are told nothing of
/// the session, and nothing they send counts.
struct Knock {
    peer: Peer,
    name: String,
    protocol: u16,
    since: Instant,
}

enum Event {
    Connected(Conn, Peer, Closed),
    Message(Conn, ToHub),
    Gone(Conn),
    Control(Control),
    /// Time passed.
    Tick,
}

struct Member {
    info: PersonInfo,
    token: [u8; 16],
    conn: Option<(Conn, Peer)>,
    left_at: Option<Instant>,
    cursor: (Option<DocId>, Vec<Sel>),
    protocol: u16,
    call: Option<CallInfo>,
    posting: Option<Posting>,
    voice: Allowance,
    /// Gets what the shared terminal writes.
    watches: bool,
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
    terminal: Option<TerminalInfo>,
    members: BTreeMap<PersonId, Member>,
    next: PersonId,
    docs: BTreeMap<DocId, Doc>,
    /// Connected, but has not said Hello; and whether their invitation
    /// still lets somebody new in.
    waiting: BTreeMap<Conn, (Peer, Closed, Instant)>,
    /// Said Hello, and wait for the one who shares to let them in.
    knocks: BTreeMap<Conn, Knock>,
    wake: Wake,
}

impl State {
    /// The person who shares is its first participant: what the others send
    /// arrives in `out`.
    fn new(setup: &Setup, out: mpsc::Sender<ToPeer>, ear: Ear, wake: Wake) -> State {
        let host = Member {
            info: PersonInfo {
                id: HOST,
                name: clean_name(setup.name, "Host"),
                host: true,
                away: false,
            },
            token: secure::random(),
            // (another type in the web app)
            #[allow(clippy::useless_conversion)]
            conn: Some((0, out.into())),
            left_at: None,
            cursor: (None, Vec::new()),
            protocol: PROTOCOL,
            call: None,
            posting: None,
            voice: Allowance::new(),
            watches: false,
        };
        State {
            can_edit: setup.can_edit,
            channel: setup.channel,
            reach: Vec::new(),
            ear,
            project: None,
            terminal: None,
            members: BTreeMap::from([(HOST, host)]),
            next: HOST + 1,
            docs: BTreeMap::new(),
            waiting: BTreeMap::new(),
            knocks: BTreeMap::new(),
            wake,
        }
    }

    /// Takes in what happened. False when the session is over: then the
    /// state is to be dropped.
    fn event(&mut self, e: Event) -> bool {
        match e {
            Event::Connected(id, tx, closed) => {
                self.waiting.insert(id, (tx, closed, Instant::now()));
            }
            Event::Message(conn, m) => self.message(conn, m),
            Event::Gone(conn) => {
                self.waiting.remove(&conn);
                if self.knocks.remove(&conn).is_some() {
                    self.tell_knocks();
                }
                if let Some(id) = self.member_of(conn) {
                    if self.channel.is_some() {
                        // they come back as somebody new
                        self.leave(id);
                    } else {
                        self.away(id);
                    }
                }
            }
            Event::Control(Control::Message(ToHub::Bye)) => {
                self.others(HOST, &ToPeer::Ended(OVER.into()));
                for k in self.knocks.values() {
                    let _ = k.peer.send(ToPeer::Ended(OVER.into()));
                }
                return false;
            }
            Event::Control(Control::End(why)) => {
                self.others(HOST, &ToPeer::Ended(why.into()));
                return false;
            }
            Event::Control(c) => self.control(c),
            Event::Tick => {}
        }
        self.forget_the_lost();
        true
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

    /// The guests whose NotepadEX knows shared terminals.
    fn with_terminal(&self) -> impl Iterator<Item = PersonId> + '_ {
        self.members
            .iter()
            .filter(|(id, m)| **id != HOST && m.protocol >= WITH_TERMINAL)
            .map(|(id, _)| *id)
    }

    /// Tells somebody of the shared folder.
    fn tell_project(&self, to: PersonId) {
        self.send(to, ToPeer::Project(self.project.clone()));
        let knows = self
            .members
            .get(&to)
            .is_some_and(|m| m.protocol >= WITH_TERMINAL);
        if let Some(p) = self.project.as_ref().filter(|_| knows) {
            self.send(to, ToPeer::Folders(p.empty.clone()));
        }
    }

    /// Whether terminal `id` is the one that is shared.
    fn shares_terminal(&self, id: u32) -> bool {
        self.terminal.as_ref().is_some_and(|t| t.id == id)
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
        m.watches = false;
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
                if secure::seal(&token) != seal {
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
        let before = self.knocks.len();
        self.knocks.retain(|_, k| {
            let on = k.since.elapsed() < KNOCK;
            if !on {
                let why = "Nobody let you in. Ask the person who shares, and join again.";
                let _ = k.peer.send(ToPeer::Ended(why.into()));
            }
            on
        });
        if self.knocks.len() != before {
            self.tell_knocks();
        }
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
                    self.tell_project(to);
                }
            }
            Control::Terminal(t) => {
                if t.as_ref().map(|t| t.id) != self.terminal.as_ref().map(|t| t.id) {
                    self.members.values_mut().for_each(|m| m.watches = false);
                }
                self.terminal = t;
                for to in self.with_terminal() {
                    self.send(to, ToPeer::Terminal(self.terminal.clone()));
                }
            }
            // (what is said of a terminal that was taken back meanwhile
            // goes to nobody)
            Control::Screen(id, ..) | Control::Output(id, _) if !self.shares_terminal(id) => {}
            Control::Screen(_, Some(to), screen) => {
                if let Some(m) = self.members.get_mut(&to) {
                    m.watches = true;
                    self.send(to, ToPeer::Output(screen));
                }
            }
            Control::Screen(_, None, bytes) | Control::Output(_, bytes) => {
                for (id, _) in self.members.iter().filter(|(_, m)| m.watches) {
                    self.send(*id, ToPeer::Output(bytes.clone()));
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
            Control::Admit(conn, yes) => self.admit(conn, yes),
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
                    ask if ask.changes() && !self.can_edit => Some("You can only watch."),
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
            ToHub::Watch => {
                if self.terminal.is_some() && id != HOST {
                    self.send(HOST, ToPeer::Watches(id));
                }
            }
            ToHub::Type(keys) => {
                let open = self.can_edit && self.terminal.as_ref().is_some_and(|t| t.typing);
                let sees = self.members.get(&id).is_some_and(|m| m.watches);
                if open && sees && id != HOST && keys.len() <= MAX_TYPED {
                    self.send(HOST, ToPeer::Typed(id, keys));
                }
            }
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
        let Some((tx, closed, _)) = self.waiting.remove(&conn) else {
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
        if back.is_none() {
            if resume.is_some() {
                return refuse("You were away for too long. Join again with the invitation.");
            }
            if let Some(why) = closed {
                return refuse(why);
            }
            if self.members.len() >= MAX_PEOPLE {
                return refuse(FULL);
            }
            // the members of a channel need nobody to let them in
            if self.channel.is_none() {
                if self.knocks.len() >= MAX_KNOCKS {
                    return refuse("Too many people wait to be let in. Try again later.");
                }
                if protocol >= WITH_WAITING {
                    let _ = tx.send(ToPeer::Waiting);
                }
                let knock = Knock {
                    peer: tx,
                    name: clean_name(name, "Guest"),
                    protocol,
                    since: Instant::now(),
                };
                self.knocks.insert(conn, knock);
                return self.tell_knocks();
            }
        }
        self.enter(conn, tx, protocol, name, back, resume);
    }

    /// Tells the one who shares who waits to be let in.
    fn tell_knocks(&self) {
        let all = self.knocks.iter().map(|(id, k)| (*id, k.name.clone()));
        self.send(HOST, ToPeer::Knocks(all.collect()));
    }

    /// The one who shares lets somebody in who waits for it, or not.
    fn admit(&mut self, conn: Conn, yes: bool) {
        // (they may have given up meanwhile)
        let Some(k) = self.knocks.remove(&conn) else {
            return;
        };
        self.tell_knocks();
        let why = match yes {
            false => DECLINED,
            true if self.members.len() >= MAX_PEOPLE => FULL,
            true => return self.enter(conn, k.peer, k.protocol, &k.name, None, None),
        };
        let _ = k.peer.send(ToPeer::Ended(why.into()));
    }

    /// Somebody takes part from now on: as the participant they were
    /// before, or as somebody new.
    fn enter(
        &mut self,
        conn: Conn,
        tx: Peer,
        protocol: u16,
        name: &str,
        back: Option<PersonId>,
        resume: Option<Resume>,
    ) {
        let id = back.unwrap_or_else(|| {
            self.next += 1;
            self.next - 1
        });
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
            watches: false,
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
            self.tell_project(id);
        }
        if protocol >= WITH_TERMINAL {
            self.send(id, ToPeer::Terminal(self.terminal.clone()));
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
