//! Channels: places where the same people meet again and again. A channel
//! is there for good, without a server that would have to run for it.
//!
//! Its members have a secret in common, and each a key of their own
//! ([`crate::members`]). An invitation has neither: with it one can ask to
//! be let in, for as long as it lasts, and whoever is there answers. Only
//! channels made by earlier versions have no such keys: everybody who has
//! their invitation is a member ([`Channel::is_open_to_all`]).
//!
//! Who goes into the channel looks for the others: at the addresses where members were
//! before, and at the relay, whose room follows from the secret. When nobody
//! answers, they open the channel themselves, with a [`Session`] like the
//! one of somebody who shares documents, and the next ones find them. When
//! they leave, the member who has been there longest opens it again, and
//! the others follow within a second or so ([`Live`]).
//!
//! Two may open it at the same time without knowing. At the relay the
//! later one takes the place of the first, which notices and joins it; and
//! on a network, every hub looks for another one now and then.
//!
//! The notes of a channel are a shared document. Every member keeps a copy
//! with *marks*: what the text was at times when all who were there had
//! the same. When members come together whose copies differ, the last mark
//! both have tells what each of them changed ([`merge`]).

use crate::hub::{MOVED, OVER, REMOVED};
use crate::members::{Asked, Guard, Key, State};
use crate::relay::Yields;
use crate::secure::{self, random, Secret};
use crate::session::{answers, Event, Options, Session, VoiceLine, CLOSED};
use crate::shared::Edits;
use crate::wire::{
    clean_name, Applicant, CallInfo, DocId, DocInfo, Keys, KnockId, Mark, Notes, PersonId, Posting,
    Tile, ToHub, Version, HOST,
};
use crate::{Invite, Meeting, Relay, Through, Wake};
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use nex_core::Document;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::net::IpAddr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

const PREFIX: &str = "notepadex-channel:";
/// Follows it in invitations that only let one ask. An earlier NotepadEX
/// finds no invitation there, instead of one it reads wrongly.
const ASKS: &str = "2:";
/// The hashes and the texts of marks that are kept.
const MARKS: usize = 400;
const TEXTS: usize = 4;
/// How often the notes are marked while somebody changes them.
const MARK_EVERY: Duration = Duration::from_secs(10);
/// Larger notes are not taken along to others.
pub const MAX_NOTES: usize = 1 << 20;
/// Members look for the channel so long before they open it themselves.
const LOOK: Duration = Duration::from_secs(3);
/// Somebody who was invited and finds nobody there tries again after this.
const AGAIN: Duration = Duration::from_secs(6);

/// A channel as a member keeps it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Channel {
    /// Stays the same when the keys change.
    pub id: [u8; 16],
    pub name: String,
    /// Of no use when there is a guard.
    pub keys: Keys,
    pub relay: Option<Relay>,
    /// Where members were reached.
    pub reach: Vec<IpAddr>,
    /// What the seal is the hash of: only the one who made it has this.
    pub owner: Option<[u8; 16]>,
    pub notes: Notes,
    /// Who belongs to it. None in a channel of an earlier version, where
    /// everybody does who has its keys.
    #[serde(default)]
    pub guard: Option<Guard>,
}

/// What an invitation has that lets one ask: the channel's number and
/// name, the key of the one who made it, the ticket, the relay with the
/// room there, and where members were reached.
type Ask = (
    [u8; 16],
    String,
    Key,
    [u8; 16],
    Option<Meeting>,
    Vec<IpAddr>,
);

/// The content of an earlier version's invitation.
type Card = ([u8; 16], String, Keys, Option<Relay>, Vec<IpAddr>);

impl Channel {
    /// `me` is the name of the one who makes it.
    pub fn new(name: &str, relay: Option<Relay>, me: &str) -> Channel {
        let id = random();
        Channel {
            id,
            name: clean_name(name, "Channel"),
            keys: Channel::no_keys(),
            relay,
            reach: Vec::new(),
            owner: None,
            notes: Notes::default(),
            guard: Some(Guard::found(id, me)),
        }
    }

    /// For a channel with a guard: an earlier version that reads it finds
    /// nobody with them.
    fn no_keys() -> Keys {
        Keys {
            secret: random(),
            seal: random(),
        }
    }

    /// Made by an earlier version: whoever has its invitation can come in,
    /// and nobody is asked.
    pub fn is_open_to_all(&self) -> bool {
        self.guard.is_none()
    }

    /// Made here, so that one can send members away.
    pub fn is_own(&self) -> bool {
        match &self.guard {
            Some(g) => g.is_root(),
            None => self.owner.is_some(),
        }
    }

    /// One can go in, or ask to be let in.
    pub fn can_enter(&self) -> bool {
        self.guard.as_ref().is_none_or(|g| g.entrance().is_some())
    }

    /// Invited, but not let in yet.
    pub fn is_asking(&self) -> bool {
        self.guard.as_ref().is_some_and(|g| !g.is_member())
    }

    /// Gives a channel of an earlier version, made here, keys for each
    /// member: from then on people are asked for. The others need a new
    /// invitation.
    pub fn close_to_strangers(&mut self, me: &str) {
        if self.guard.is_none() && self.owner.take().is_some() {
            self.keys = Channel::no_keys();
            self.guard = Some(Guard::found(self.id, me));
        }
    }

    /// The line of text to give to others. It lets them ask for so long
    /// from now on, or in a channel of an earlier version come in for good.
    pub fn invite(&mut self, lifetime: Duration) -> String {
        let reach = self.addresses();
        let Some(g) = &mut self.guard else {
            return self.invitation(reach);
        };
        let ticket = g.ticket(lifetime);
        let root = g.root();
        let ask: Ask = (
            self.id,
            self.name.clone(),
            root,
            ticket.secret,
            self.meeting(),
            reach,
        );
        format!(
            "{PREFIX}{ASKS}{}",
            URL_SAFE_NO_PAD.encode(crate::wire::encode(&ask))
        )
    }

    /// Where members may be reached.
    fn addresses(&self) -> Vec<IpAddr> {
        let mut reach = crate::reach::local_addresses();
        reach.extend(self.reach.iter().filter(|ip| !ip.is_loopback()));
        let mut seen = std::collections::HashSet::new();
        reach.retain(|ip| seen.insert(*ip));
        reach.truncate(12);
        reach
    }

    fn invitation(&self, reach: Vec<IpAddr>) -> String {
        let card: Card = (
            self.id,
            self.name.clone(),
            self.keys.clone(),
            self.relay.clone(),
            reach,
        );
        format!(
            "{PREFIX}{}",
            URL_SAFE_NO_PAD.encode(crate::wire::encode(&card))
        )
    }

    /// Reads an invitation out of what somebody pasted, line breaks and
    /// words around it included.
    pub fn parse(text: &str) -> Option<Channel> {
        let rest = &text[text.find(PREFIX)? + PREFIX.len()..];
        // the line may be broken right after the prefix
        let (asks, rest) = match rest.trim_start().strip_prefix(ASKS) {
            Some(rest) => (true, rest),
            None => (false, rest),
        };
        let mut code = String::new();
        for word in rest.split_whitespace() {
            code.extend(
                word.chars()
                    .take_while(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_'),
            );
            let read = match asks {
                true => Channel::read_ask(&code),
                false => Channel::read(&code),
            };
            if let Some(c) = read {
                return Some(c);
            }
            if code.len() > 4096 {
                break;
            }
        }
        None
    }

    fn read_ask(code: &str) -> Option<Channel> {
        let bytes = URL_SAFE_NO_PAD.decode(code).ok()?;
        let (ask, rest) = postcard::take_from_bytes::<Ask>(&bytes).ok()?;
        let (id, name, root, secret, meeting, mut reach) = ask;
        reach.truncate(crate::hub::MAX_REACH);
        let relay = match &meeting {
            Some(m) => Some(Relay::parse(&m.relay.to_string()).filter(|p| *p == m.relay)?),
            None => None,
        };
        let room = meeting.map(|m| m.room);
        rest.is_empty().then(|| Channel {
            id,
            name: clean_name(&name, "Channel"),
            keys: Channel::no_keys(),
            relay,
            reach,
            owner: None,
            notes: Notes::default(),
            guard: Some(Guard::invited(id, root, Asked { secret, room })),
        })
    }

    fn read(code: &str) -> Option<Channel> {
        let bytes = URL_SAFE_NO_PAD.decode(code).ok()?;
        let (card, rest) = postcard::take_from_bytes::<Card>(&bytes).ok()?;
        let (id, name, keys, relay, reach) = card;
        // an address that would be written like this
        let relay = match relay {
            Some(r) => Some(Relay::parse(&r.to_string()).filter(|p| *p == r)?),
            None => None,
        };
        rest.is_empty().then(|| Channel {
            id,
            name: clean_name(&name, "Channel"),
            keys,
            relay,
            reach,
            owner: None,
            notes: Notes::default(),
            guard: None,
        })
    }

    /// Takes over a newer invitation to the same channel. The notes stay.
    /// False when it is not one: then nothing changes.
    pub fn renew(&mut self, new: Channel) -> bool {
        match (&mut self.guard, new.guard) {
            (Some(g), Some(n)) if g.root() == n.root() => {
                if g.is_member() {
                    self.know(&new.reach);
                    return true;
                }
                // the key stays: some may know it already
                g.asked = n.asked;
            }
            // of an earlier version, or somebody else's of the same number
            (Some(_), _) => return false,
            (None, guard) => self.guard = guard,
        }
        self.name = new.name;
        if self.keys != new.keys {
            self.keys = new.keys;
            self.owner = None;
        }
        self.relay = new.relay;
        self.know(&new.reach);
        true
    }

    /// Remembers where members are, the newest first.
    fn know(&mut self, new: &[IpAddr]) -> bool {
        let mut all: Vec<IpAddr> = new.to_vec();
        all.extend(self.reach.iter().filter(|ip| !new.contains(ip)));
        all.truncate(crate::hub::MAX_REACH);
        let changed = all != self.reach;
        self.reach = all;
        changed
    }

    /// The port that a hub of this channel tries first.
    fn port(&self) -> u16 {
        // (the secret of a channel with a guard changes: who was away then
        // has to find the others all the same)
        let from = match &self.guard {
            Some(_) => &self.id,
            None => &self.keys.secret,
        };
        let [a, b] = secure::derive(b"NotepadEX channel port\0", from);
        // below the ports that systems hand out
        20_000 + u16::from_be_bytes([a, b]) % 12_000
    }

    /// What one connects with.
    fn secret(&self) -> Secret {
        match &self.guard {
            Some(g) => g.entrance().unwrap_or(self.keys.secret),
            None => self.keys.secret,
        }
    }

    /// What the hub shows the relay to get its room.
    fn room(secret: &Secret) -> [u8; 32] {
        secure::derive(b"NotepadEX channel room\0", secret)
    }

    fn meeting(&self) -> Option<Meeting> {
        let relay = self.relay.clone()?;
        // somebody who was invited knows the room, but not what opens it
        let asked = self.guard.as_ref().filter(|g| !g.is_member());
        match asked.and_then(|g| g.asked.as_ref()) {
            Some(a) => a.room.map(|room| Meeting { relay, room }),
            None => Some(Meeting::new(relay, &Channel::room(&self.secret()))),
        }
    }

    /// The way to the hub, wherever it is.
    fn way(&self, but: &[IpAddr]) -> Invite {
        let port = self.port();
        Invite {
            secret: self.secret(),
            addresses: self
                .reach
                .iter()
                .filter(|ip| !but.contains(ip))
                .map(|ip| (*ip, port))
                .collect(),
            meeting: self.meeting(),
        }
    }
}

// ----- the notes -----------------------------------------------------------

fn hash(text: &str) -> u64 {
    let h = Sha256::digest(text.as_bytes());
    u64::from_be_bytes(std::array::from_fn(|i| h[i]))
}

impl Notes {
    /// Everybody who is there has this text.
    pub fn mark(&mut self, text: String) {
        let hash = hash(&text);
        if self.marks.last().is_some_and(|m| m.hash == hash) {
            return;
        }
        self.marks.push(Mark {
            hash,
            text: Some(text),
        });
        let old = self.marks.len().saturating_sub(MARKS);
        self.marks.drain(..old);
        let plain = self.marks.len().saturating_sub(TEXTS);
        self.marks[..plain].iter_mut().for_each(|m| m.text = None);
    }
}

/// The notes of two members who did not know what the other one wrote.
/// Nothing is lost: where both changed the same lines, both versions stay.
pub fn merge(ours: &Notes, theirs: &Notes) -> Notes {
    let common = ours
        .marks
        .iter()
        .rev()
        .find(|m| theirs.marks.iter().any(|t| t.hash == m.hash));
    let base = common.and_then(|m| {
        let there = theirs.marks.iter().find(|t| t.hash == m.hash);
        m.text.as_ref().or(there.and_then(|t| t.text.as_ref()))
    });
    let (a, b) = (&ours.text, &theirs.text);
    let merged = base.and_then(|base| {
        let m = nex_sync::merge_text(base.as_bytes(), a.as_bytes(), b.as_bytes())?;
        String::from_utf8(m).ok()
    });
    let text = merged.unwrap_or_else(|| {
        // one was the other once: it is only older
        let past = |of: &Notes, text: &str| of.marks.iter().any(|m| m.hash == hash(text));
        if a == b || b.trim().is_empty() || past(ours, b) {
            a.clone()
        } else if a.trim().is_empty() || past(theirs, a) {
            b.clone()
        } else {
            both(a, b)
        }
    });
    let mut marks = theirs.marks.clone();
    marks.retain(|t| !ours.marks.iter().any(|m| m.hash == t.hash));
    marks.extend(ours.marks.iter().cloned());
    Notes { text, marks }
}

/// Both versions: the lines they share once, and the others one after the
/// other.
fn both(a: &str, b: &str) -> String {
    let mut out = String::with_capacity(a.len() + b.len());
    for change in similar::TextDiff::from_lines(a, b).iter_all_changes() {
        if !out.is_empty() && !out.ends_with('\n') {
            out.push('\n');
        }
        out.push_str(change.value());
    }
    out
}

/// The edits that make `new` of `old`, line by line, so that what somebody
/// writes in another line meanwhile stays in its place.
pub fn line_edits(old: &str, new: &str) -> Edits {
    let diff = similar::TextDiff::from_lines(old, new);
    let ends = |lines: &[&str]| {
        let mut at = 0;
        let mut all = vec![0];
        all.extend(lines.iter().map(|l| {
            at += l.len();
            at
        }));
        all
    };
    let was: Vec<&str> = old.split_inclusive('\n').collect();
    let is: Vec<&str> = new.split_inclusive('\n').collect();
    let (was, is) = (ends(&was), ends(&is));
    diff.ops()
        .iter()
        .filter(|op| op.tag() != similar::DiffTag::Equal)
        .map(|op| {
            let (o, n) = (op.old_range(), op.new_range());
            (
                was[o.start]..was[o.end],
                new[is[n.start]..is[n.end]].to_string(),
            )
        })
        .collect()
}

// ----- being in a channel --------------------------------------------------

/// What happened in a channel since the last [`Live::poll`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum News {
    Joined(String),
    Left(String),
    /// Somebody takes part in the call, or no longer.
    Called(PersonId, bool),
    /// Somebody shows a session.
    Posted(PersonId),
    /// Somebody shows a screen, or no longer ([`Event::Screened`]).
    Screened(PersonId, bool),
    /// What changed on it ([`Event::Tiles`]).
    Tiles(PersonId, u32, Vec<Tile>),
    /// Somebody with this name wants to be let in ([`Live::applicants`]).
    Applied(String),
    /// This one waits to be let in.
    Waiting,
    /// This one was let in.
    Admitted,
    /// The people have other numbers now: the channel is open elsewhere.
    Again,
    /// The notes are there ([`Live::notes`]), in a new shared document.
    Notes,
    /// [`Live::channel`] is to be kept.
    Keep,
    /// One is no longer in it, and why.
    Out(String),
}

/// A member in a channel; dropping it leaves.
pub struct Live {
    pub channel: Channel,
    name: String,
    session: Option<Session>,
    /// When to look for the others again.
    look_at: Option<Instant>,
    /// Nobody was found: this member opens the channel after this.
    alone: Duration,
    /// Set when another member took the channel's place at the relay.
    moved: Arc<AtomicBool>,
    /// Set when a member was found who has the channel open, too.
    double: Arc<AtomicBool>,
    next_probe: Instant,
    call: Option<CallInfo>,
    posting: Option<Posting>,
    voice: VoiceLine,
    notes: Option<DocId>,
    /// Marks to be made of the notes as of these versions.
    marks: Vec<Version>,
    /// What others brought along, to be merged in.
    brought: Vec<Notes>,
    /// The notes there have what this member had.
    settled: bool,
    marked: Instant,
    /// A member waits for the next mark.
    owed: bool,
    /// The notes changed since the last mark.
    dirty: bool,
    /// The notes as they were looked at last.
    seen: Version,
    /// The proof for the keys that were asked for.
    next_owner: Option<[u8; 16]>,
    /// For the next [`Live::poll`].
    late: Vec<News>,
    wake: Wake,
}

impl Live {
    /// Goes into a channel.
    pub fn enter(channel: Channel, name: &str, wake: Wake) -> Live {
        let mut live = Live {
            channel,
            name: name.to_string(),
            session: None,
            look_at: None,
            alone: Duration::ZERO,
            moved: Arc::default(),
            double: Arc::default(),
            next_probe: Instant::now(),
            call: None,
            posting: None,
            voice: VoiceLine::default(),
            notes: None,
            marks: Vec::new(),
            brought: Vec::new(),
            settled: false,
            marked: Instant::now(),
            owed: false,
            dirty: false,
            seen: Version::new(),
            next_owner: None,
            late: Vec::new(),
            wake,
        };
        live.look(LOOK);
        live
    }

    /// Before [`Live::poll`], while [`Live::notes`] is None: what is
    /// written in the notes until they are shared again.
    pub fn meanwhile(&mut self, doc: &Document) {
        if self.notes.is_none() {
            self.channel.notes.text = doc.rope().to_string();
        }
    }

    /// The session came to an unusual end: starts again.
    pub fn mend(&mut self) {
        if !self.channel.can_enter() {
            return;
        }
        if self.session.is_none() && self.look_at.is_none() {
            self.later(Duration::from_secs(2), LOOK);
        }
    }

    /// The session this channel runs on at the moment.
    pub fn session(&self) -> Option<&Session> {
        self.session.as_ref()
    }

    /// The same, to bring the notes in the editor and the shared ones
    /// together. Put it back.
    pub fn session_mut(&mut self) -> &mut Option<Session> {
        &mut self.session
    }

    /// Together with the others, or waiting for them.
    pub fn is_in(&self) -> bool {
        self.session.as_ref().is_some_and(|s| s.is_live())
    }

    /// This computer passes on what the others send.
    pub fn is_hub(&self) -> bool {
        self.session.as_ref().is_some_and(|s| s.is_host())
    }

    /// Whether members can join through the relay, as far as known here.
    pub fn through(&self) -> Through {
        self.session.as_ref().map_or(Through::Off, |s| s.through())
    }

    /// The shared document of the notes.
    pub fn notes(&self) -> Option<DocId> {
        self.notes.filter(|_| self.is_in())
    }

    pub fn voice(&self) -> VoiceLine {
        self.voice.clone()
    }

    pub fn call(&self) -> Option<CallInfo> {
        self.call
    }

    pub fn set_call(&mut self, call: Option<CallInfo>) {
        self.call = call;
        if let Some(s) = &mut self.session {
            s.set_call(call);
        }
    }

    pub fn posting(&self) -> Option<&Posting> {
        self.posting.as_ref()
    }

    /// Shows a session to the others, or no longer.
    pub fn post(&mut self, posting: Option<Posting>) {
        if self.posting != posting {
            self.posting = posting;
            self.tell(ToHub::Post(self.posting.clone()));
        }
    }

    fn tell(&self, m: ToHub) {
        if let Some(s) = &self.session {
            s.send(m);
        }
    }

    /// Whether somebody lets one in at the moment, or not, and the code
    /// that they see next to one's name.
    pub fn code(&self) -> Option<String> {
        self.session.as_ref()?.code()
    }

    /// Who waits to be let in.
    pub fn applicants(&self) -> &[Applicant] {
        self.session.as_ref().map_or(&[], |s| s.applicants())
    }

    /// Lets in one of them, as a member for good, or sends them away.
    pub fn admit(&mut self, id: KnockId, yes: bool) {
        let (Some(g), Some(s)) = (&self.channel.guard, &mut self.session) else {
            return;
        };
        let Some(a) = s.applicants().iter().find(|a| a.id == id) else {
            return;
        };
        let entry = yes.then(|| g.certify(a.key, &a.name));
        s.send(ToHub::Admit(id, entry));
        s.answered(id);
    }

    /// The line of text to give to somebody ([`Channel::invite`]).
    pub fn invite(&mut self, lifetime: Duration) -> String {
        let line = self.channel.invite(lifetime);
        self.tell_guard();
        line
    }

    /// Invitations sent so far let nobody ask any more.
    pub fn void_invitations(&mut self) {
        if let Some(g) = &mut self.channel.guard {
            g.void_tickets();
        }
        self.tell_guard();
    }

    /// Tells the others what is new here of the members and invitations.
    fn tell_guard(&self) {
        let Some(g) = &self.channel.guard else {
            return;
        };
        self.tell(ToHub::Know(g.state().clone()));
        if let Some(s) = &self.session {
            s.admit_with(g);
        }
    }

    /// The members who are not here now, with the names they gave.
    pub fn away(&self) -> Vec<(Key, String)> {
        let (Some(g), Some(s), true) = (&self.channel.guard, &self.session, self.is_in()) else {
            return Vec::new();
        };
        let here: Vec<Key> = s.people.keys().filter_map(|id| s.key_of(*id)).collect();
        let me = g.key();
        let mut all = g.members();
        all.retain(|(k, _)| *k != me && !here.contains(k));
        all.sort_by_key(|m| m.1.to_lowercase());
        all
    }

    /// Sends somebody away who is there, for the one who made the channel.
    pub fn remove(&mut self, who: PersonId) {
        if self.channel.guard.is_some() {
            let key = self.session.as_ref().and_then(|s| s.key_of(who));
            if let Some(key) = key {
                self.remove_member(key);
            }
            return;
        }
        // of an earlier version: the channel gets new keys, which those
        // who are there now receive
        let Some(token) = self.channel.owner else {
            return;
        };
        let owner = random();
        let keys = Keys {
            secret: random(),
            seal: secure::seal(&owner),
        };
        self.next_owner = Some(owner);
        self.tell(ToHub::Rekey(token, who, keys));
    }

    /// Sends a member away for good, whether they are there or not.
    pub fn remove_member(&mut self, key: Key) {
        let hub = self.session.as_ref().and_then(|s| s.hub_key());
        let Some(g) = self.channel.guard.as_mut().filter(|g| g.is_root()) else {
            return;
        };
        g.remove(key);
        let state = g.state().clone();
        self.late.push(News::Keep);
        if hub == Some(key) {
            // they pass on what the others send, and must not see the new
            // secret: the others hear that they are out, leave them, and
            // find this member at the old places
            self.tell(ToHub::Know(state.without_newest()));
            self.keep_text();
            self.later(Duration::from_millis(300), Duration::from_millis(500));
        } else {
            self.tell(ToHub::Know(state));
            if self.is_hub() {
                self.reopen();
            }
        }
    }

    /// The channel has a new secret: opens it again with that.
    fn reopen(&mut self) {
        self.keep_text();
        if let Some(s) = &mut self.session {
            s.leave_with(Some(MOVED));
        }
        let mut news = std::mem::take(&mut self.late);
        self.open(&mut news);
        self.late = news;
    }

    /// Takes in what somebody else knows of the members. True when the
    /// session is another one now.
    fn know(&mut self, state: State, news: &mut Vec<News>) -> bool {
        let hub = self.is_hub();
        let (Some(g), Some(s)) = (&mut self.channel.guard, &self.session) else {
            return false;
        };
        let (was_in, before) = (g.is_member(), g.secrets().next());
        if !g.merge(state) {
            return false;
        }
        news.push(News::Keep);
        if g.is_expelled() {
            // (the hub says goodbye next, which may come too late to be read:
            // this one cannot go in any more)
            self.sent_away(news);
            return true;
        }
        if !g.is_member() {
            return false;
        }
        g.asked = None;
        if !was_in {
            news.push(News::Admitted);
        }
        if hub {
            if g.secrets().next() != before {
                self.reopen();
                return true;
            }
            s.admit_with(g);
        } else if s.hub_key().is_some_and(|k| !g.has(&k)) {
            // who has it open was sent away
            let rank = s.people.keys().filter(|o| **o != HOST && **o < s.me);
            let rank = rank.count() as u32;
            self.keep_text();
            self.later(Duration::from_millis(700), 2 * LOOK + rank * LOOK);
            return true;
        }
        false
    }

    fn look(&mut self, patience: Duration) {
        self.look_at = None;
        self.alone = patience;
        // (its end would hang up the new one's voice line)
        self.session = None;
        self.forget();
        if !self.channel.can_enter() {
            return;
        }
        let mut c = self.channel.clone();
        // a member on this computer, too
        c.know(&crate::reach::local_addresses());
        self.session = Some(Session::connect(
            c.way(&[]),
            &self.name,
            patience,
            true,
            c.guard,
            self.voice.clone(),
            self.wake.clone(),
        ));
    }

    /// What belongs to the session that is over.
    fn forget(&mut self) {
        self.notes = None;
        self.marks.clear();
        self.brought.clear();
        self.settled = false;
        self.owed = false;
        self.seen.clear();
    }

    /// Opens the channel for the others.
    fn open(&mut self, news: &mut Vec<News>) {
        self.look_at = None;
        self.session = None;
        self.forget();
        self.moved = Arc::default();
        self.double = Arc::default();
        let c = &self.channel;
        let options = Options {
            name: self.name.clone(),
            can_edit: true,
            internet: false,
            relay: c.relay.clone(),
            lifetime: Duration::ZERO, // (of no meaning: see below)
        };
        let setup = crate::hub::Setup {
            name: &self.name,
            can_edit: true,
            secret: c.secret(),
            // it is the members' own; who may come with what else, the
            // guard knows
            lifetime: None,
            port: c.port(),
            channel: Some(c.keys.seal),
            guard: c.guard.clone(),
        };
        let there = Invite {
            addresses: Vec::new(),
            ..c.way(&[])
        };
        let yields = Yields {
            taken: Arc::new(move || answers(&there)),
            moved: self.moved.clone(),
        };
        let session = Session::start(
            &options,
            setup,
            Channel::room(&c.secret()),
            Some(yields),
            self.voice.clone(),
            self.wake.clone(),
        );
        let mut session = match session {
            Ok(s) => s,
            Err(e) => {
                self.session = None;
                self.look_at = Some(Instant::now() + Duration::from_secs(10));
                news.push(News::Out(format!("The channel could not be opened: {e}")));
                return;
            }
        };
        if let (Some(relay), Some(g)) = (&c.relay, &c.guard) {
            for old in g.secrets().skip(1) {
                session.also_at(relay, Channel::room(&old));
            }
        }
        let text = &self.channel.notes.text;
        self.notes = session.share_text(self.notes_info(), text);
        session.set_call(self.call);
        self.session = Some(session);
        self.settled = true;
        self.next_probe = Instant::now() + self.pause();
        self.greet();
        news.push(News::Again);
        news.push(News::Notes);
    }

    fn notes_info(&self) -> DocInfo {
        DocInfo {
            name: format!("{} notes.md", self.channel.name),
            eol: "lf".into(),
            language: None,
        }
    }

    /// What everybody in the channel is to know.
    fn greet(&self) {
        self.tell(ToHub::Reach(crate::reach::local_addresses()));
        if self.posting.is_some() {
            self.tell(ToHub::Post(self.posting.clone()));
        }
    }

    /// How long until this hub looks for another one: at random, or two of
    /// them could find each other at the same time, again and again.
    fn pause(&self) -> Duration {
        let [r] = random::<1>();
        let company = self.session.as_ref().is_some_and(|s| !s.people.is_empty());
        let least = if company { 60_000 } else { 8_000 };
        Duration::from_millis(least + u64::from(r) * least / 255)
    }

    /// Looks for another hub on the network, on a thread.
    fn probe(&mut self) {
        self.next_probe = Instant::now() + self.pause();
        let way = Invite {
            meeting: None,
            ..self.channel.way(&crate::reach::local_addresses())
        };
        if way.addresses.is_empty() {
            return;
        }
        let (double, wake) = (self.double.clone(), self.wake.clone());
        let _ = std::thread::Builder::new()
            .name("channel-probe".into())
            .spawn(move || {
                if answers(&way) {
                    double.store(true, Ordering::Relaxed);
                    wake();
                }
            });
    }

    /// Takes in what arrived. Call it at least once a second; after it,
    /// bring the notes in the editor and the shared ones together, and
    /// then call [`Live::settle`].
    pub fn poll(&mut self) -> Vec<News> {
        let mut news = std::mem::take(&mut self.late);
        if !self.channel.can_enter() {
            news.push(News::Out(format!(
                "You need a new invitation to the channel \"{}\".",
                self.channel.name
            )));
            return news;
        }
        if self.look_at.is_some_and(|t| Instant::now() >= t) {
            self.look(self.alone);
        }
        let Some(session) = &mut self.session else {
            return news;
        };
        let was_in = session.is_live();
        let others: Vec<PersonId> = session.people.keys().copied().collect();
        let me = session.me;
        for e in session.poll() {
            match e {
                Event::Connected => {
                    if let Some(s) = &mut self.session {
                        s.set_call(self.call);
                    }
                    self.settled = false;
                    news.push(News::Again);
                }
                Event::Opened(id) => {
                    self.notes = Some(id);
                    news.push(News::Notes);
                    self.tell_guard();
                    self.greet();
                    self.tell(ToHub::Bring(self.channel.notes.clone()));
                }
                Event::Closed(_) | Event::Lost => {}
                Event::Joined(name) => news.push(News::Joined(name)),
                Event::Left(name) => {
                    news.push(News::Left(name));
                    self.mark();
                }
                Event::Called(id, on) => news.push(News::Called(id, on)),
                Event::Posted(id) => news.push(News::Posted(id)),
                Event::Screened(id, on) => news.push(News::Screened(id, on)),
                Event::Tiles(id, screen, tiles) => news.push(News::Tiles(id, screen, tiles)),
                Event::Marked(id, version) => {
                    if self.notes == Some(id) {
                        self.marks.push(version);
                    }
                }
                Event::Brought(notes) => self.brought.push(notes),
                Event::Reach(all) => {
                    let mine = crate::reach::local_addresses();
                    let all: Vec<IpAddr> = all.into_iter().filter(|a| !mine.contains(a)).collect();
                    if self.channel.know(&all) {
                        news.push(News::Keep);
                    }
                }
                Event::Know(state) => {
                    if self.know(state, &mut news) {
                        news.append(&mut self.late);
                        return news;
                    }
                }
                Event::Applied(a) => news.push(News::Applied(a.name)),
                Event::Waiting => news.push(News::Waiting),
                Event::Rekeyed(_) if self.channel.guard.is_some() => {}
                Event::Rekeyed(keys) => {
                    self.rekeyed(keys, &mut news);
                    return news;
                }
                Event::Ended(why) => {
                    self.ended(&why, was_in, me, &others, &mut news);
                    return news;
                }
                // of sessions with a folder or a terminal
                Event::Project
                | Event::Answered(..)
                | Event::Asked(..)
                | Event::Renamed(_)
                | Event::Terminal
                | Event::Output(_)
                | Event::Watches(_)
                | Event::Typed(..)
                | Event::Knocked(_) => {}
            }
        }
        if self.is_hub() {
            if self.moved.load(Ordering::Relaxed) || self.double.load(Ordering::Relaxed) {
                self.step_aside();
                news.push(News::Keep);
            } else if Instant::now() >= self.next_probe {
                self.probe();
            }
        }
        news
    }

    /// Another member has the channel open: goes there, with everybody.
    fn step_aside(&mut self) {
        self.keep_text();
        if let Some(s) = &mut self.session {
            s.leave_with(Some(MOVED));
        }
        self.look(2 * LOOK);
    }

    fn rekeyed(&mut self, keys: Keys, news: &mut Vec<News>) {
        self.keep_text();
        let next = self.next_owner.take();
        self.channel.owner = next.filter(|o| secure::seal(o) == keys.seal);
        self.channel.keys = keys;
        news.push(News::Keep);
        let first = self.is_hub();
        if let Some(s) = &mut self.session {
            s.leave_with(Some(MOVED));
        }
        if first {
            self.open(news);
        } else {
            self.later(Duration::from_millis(700), 2 * LOOK);
        }
    }

    fn later(&mut self, pause: Duration, patience: Duration) {
        self.session = None;
        self.forget();
        self.look_at = Some(Instant::now() + pause);
        self.alone = patience;
        // the frame that looks has to come
        let wake = self.wake.clone();
        std::thread::spawn(move || {
            std::thread::sleep(pause + Duration::from_millis(5));
            wake();
        });
    }

    /// The session is over: finds the others again, or opens the channel.
    fn ended(
        &mut self,
        why: &str,
        was_in: bool,
        me: PersonId,
        others: &[PersonId],
        news: &mut Vec<News>,
    ) {
        if why == REMOVED {
            return self.sent_away(news);
        }
        if self.channel.is_asking() {
            let reached = self.session.as_ref().is_some_and(|s| s.reached());
            return match why {
                // whoever had it open left: somebody else will
                OVER | MOVED | CLOSED => self.later(Duration::from_secs(1), 2 * LOOK),
                _ if reached => {
                    self.session = None;
                    news.push(News::Out(why.into()));
                }
                // nobody is there who could let one in
                _ => self.later(AGAIN, LOOK),
            };
        }
        self.keep_text();
        if !was_in {
            if self.session.as_ref().is_some_and(|s| s.reached()) {
                // it is full, or another version
                self.session = None;
                return news.push(News::Out(why.into()));
            }
            // nobody was there
            return self.open(news);
        }
        news.push(News::Keep);
        // the one who has been here longest opens it, the others follow
        let before = others.iter().filter(|o| **o != HOST && **o < me).count() as u32;
        if why == OVER && before == 0 {
            self.open(news);
        } else if why == OVER || why == MOVED {
            self.later(Duration::from_millis(700), 2 * LOOK + before * LOOK);
        } else {
            // it may be the connection of this computer that is gone
            self.later(Duration::from_millis(300), 2 * LOOK + before * LOOK);
        }
    }

    /// This one was removed from the channel.
    fn sent_away(&mut self, news: &mut Vec<News>) {
        self.keep_text();
        self.session = None;
        // a new invitation starts from the beginning
        if self.channel.guard.as_mut().is_some_and(Guard::expelled) {
            news.push(News::Keep);
        }
        news.push(News::Out(format!(
            "You were removed from the channel \"{}\".",
            self.channel.name
        )));
    }

    /// Tells everybody to remember the notes as they are.
    fn mark(&mut self) {
        self.marked = Instant::now();
        self.owed = false;
        if let (true, Some(s), Some(id)) = (self.is_hub(), &self.session, self.notes) {
            s.mark(id);
        }
    }

    /// Keeps the text there is now, for the time after the session.
    fn keep_text(&mut self) {
        let shared = self.notes.zip(self.session.as_mut());
        if let Some(d) = shared.and_then(|(id, s)| s.docs.get_mut(&id)) {
            // what arrived last, too
            if d.sync_closed().is_err() {
                return;
            }
            let text = d.text();
            self.channel.notes.text = if self.settled {
                text
            } else {
                // it ended before the first mark: what this member brought
                // may be in there or not
                let there = Notes {
                    text,
                    marks: Vec::new(),
                };
                merge(&there, &self.channel.notes).text
            };
        }
    }

    /// Looks after the notes, once the shared ones have no news. `open` is
    /// the document in the editor, if there is one.
    pub fn settle(&mut self, open: Option<&mut Document>) -> Vec<News> {
        let mut news = Vec::new();
        let hub = self.is_hub();
        let Some((id, session)) = self.notes.zip(self.session.as_mut()) else {
            return news;
        };
        let Some(shared) = session.docs.get(&id) else {
            return news;
        };
        if shared.has_news() {
            return news;
        }
        let version = shared.seen();
        let changed = version != self.seen;
        self.seen = version;
        if !changed && self.marks.is_empty() && self.brought.is_empty() && !hub {
            return news;
        }
        if changed && self.settled {
            self.channel.notes.text = shared.text();
        }
        let mut left = Vec::new();
        for version in std::mem::take(&mut self.marks) {
            match shared.text_at(&version) {
                Some(then) => {
                    if !self.settled {
                        // the first mark is made when what this member
                        // brought is in
                        self.settled = true;
                        self.channel.notes.text = shared.text();
                    }
                    self.channel.notes.mark(then);
                    news = vec![News::Keep];
                }
                None => left.push(version),
            }
        }
        self.marks = left;
        if !hub {
            return news;
        }
        if !self.brought.is_empty() {
            let text = shared.text();
            let mut all = Notes {
                text: text.clone(),
                marks: self.channel.notes.marks.clone(),
            };
            for theirs in self.brought.drain(..) {
                if theirs.text.len() <= MAX_NOTES {
                    all = merge(&all, &theirs);
                }
            }
            let edits = line_edits(&text, &all.text);
            self.channel.notes = all;
            self.owed = true;
            match open {
                // they go out with the next frame
                Some(doc) => {
                    doc.apply_remote_edits(&edits);
                    (self.wake)();
                }
                None => {
                    session.rewrite(id, &edits);
                    self.mark();
                }
            }
            return vec![News::Keep];
        }
        self.dirty |= changed;
        let late = self.marked.elapsed() >= MARK_EVERY;
        if self.owed || self.dirty && late {
            if session.people.is_empty() {
                // nobody else has it: it is only kept
                self.marked = Instant::now();
                self.owed = false;
                news = vec![News::Keep];
            } else {
                self.mark();
            }
            self.dirty = false;
        }
        news
    }

    /// Leaves; returns what is to be kept.
    pub fn leave(mut self) -> Channel {
        self.keep_text();
        if let Some(s) = &mut self.session {
            s.leave();
        }
        self.channel.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn notes(text: &str, marks: &[&str]) -> Notes {
        let mut n = Notes::default();
        marks.iter().for_each(|m| n.mark(m.to_string()));
        n.text = text.into();
        n
    }

    #[test]
    fn invitations_read_back() {
        let relay = Relay::parse("relay.example.com");
        let mut c = Channel::new("Team \u{1f680}", relay, "Ann");
        let line = c.invite(Duration::from_secs(60));
        assert!(line.starts_with(PREFIX) && line.len() < 420, "{line}");
        let (a, b) = line.split_at(60);
        let got = Channel::parse(&format!("Come: {a}\r\n{b}\r\nBye")).unwrap();
        assert!(!got.is_own() && got.is_asking() && !got.reach.is_empty());
        assert_eq!((got.id, &got.name, got.port()), (c.id, &c.name, c.port()));
        // it leads to the members without telling their secret
        assert_eq!(got.meeting(), c.meeting());
        assert_ne!(got.secret(), c.secret());
        // an earlier version does not take it for its own
        assert_eq!(Channel::read("2"), None);
        assert_eq!(Channel::parse(&line[..line.len() - 5]), None);
        assert_eq!(Channel::parse("notepadex-share:AAAA"), None);
    }

    #[test]
    fn who_is_removed_hears_why_without_a_goodbye() {
        let mut ann = Channel::new("Team", None, "Ann");
        let line = ann.invite(Duration::from_secs(60));
        let mut bob = Channel::parse(&line).unwrap();
        let (a, b) = (ann.guard.as_mut().unwrap(), bob.guard.as_mut().unwrap());
        a.merge(a.certify(b.key(), "Bob").into());
        b.merge(a.state().clone());
        b.asked = None;
        a.remove(b.key());
        let proof = a.removal(&b.key()).unwrap();

        // the proof is there, and what the hub says next is not yet
        let mut live = Live::enter(bob, "Bob", Arc::new(|| {}));
        let mut news = Vec::new();
        live.know(proof, &mut news);
        news.extend(live.poll());
        let why = news.iter().find_map(|n| match n {
            News::Out(why) => Some(why.as_str()),
            _ => None,
        });
        assert_eq!(why, Some("You were removed from the channel \"Team\"."));
        assert!(live.session.is_none() && !live.channel.can_enter());
    }

    #[test]
    fn who_was_away_gets_the_new_notes() {
        let old = notes("a\nb\n", &["a\n", "a\nb\n"]);
        let new = notes("a\nb\nc\n", &["a\n", "a\nb\n", "a\nb\nc\n"]);
        assert_eq!(merge(&old, &new).text, "a\nb\nc\n");
        assert_eq!(merge(&new, &old).text, "a\nb\nc\n");
        // what was deleted meanwhile does not come back
        let less = notes("b\n", &["a\n", "a\nb\n", "b\n"]);
        assert_eq!(merge(&old, &less).text, "b\n");
        // somebody new
        assert_eq!(merge(&new, &Notes::default()).text, "a\nb\nc\n");
        assert_eq!(merge(&Notes::default(), &new).text, "a\nb\nc\n");
    }

    #[test]
    fn what_both_wrote_alone_is_kept() {
        let a = notes("one\ntwo\nthree\nAnn\n", &["one\ntwo\nthree\n"]);
        let b = notes("Bob\none\nthree\n", &["one\ntwo\nthree\n"]);
        assert_eq!(merge(&a, &b).text, "Bob\none\nthree\nAnn\n");
        // the same line: both versions
        let a = notes("one\n2\n", &["one\ntwo\n"]);
        let b = notes("one\nTWO\n", &["one\ntwo\n"]);
        assert_eq!(merge(&a, &b).text, "one\n2\nTWO\n");
        // no common past at all
        let (a, b) = (notes("x\nsame\n", &[]), notes("y\nsame", &[]));
        let m = merge(&a, &b).text;
        assert!(m.contains("x\n") && m.contains("y\n") && m.contains("same"));
    }

    #[test]
    fn a_common_past_is_found_among_many_marks() {
        let mut a = notes("0\n", &["0\n"]);
        let b = notes("0\nBob\n", &["0\n"]);
        for i in 1..1000 {
            a.mark(format!("{i}\n0\n"));
        }
        a.text = "999\n0\n".into();
        assert_eq!(a.marks.len(), MARKS);
        assert_eq!(a.marks.iter().filter(|m| m.text.is_some()).count(), TEXTS);
        // forgotten here: nothing is lost all the same
        let m = merge(&a, &b).text;
        assert!(m.contains("999\n") && m.contains("Bob\n"), "{m}");
        a.marks[0] = b.marks[0].clone();
        assert_eq!(merge(&a, &b).text, "999\n0\nBob\n");
    }

    #[test]
    fn line_edits_make_the_new_text() {
        for (old, new) in [
            ("", "a"),
            ("a\nb\nc", "a\nc"),
            ("a\nb\nc\n", "x\na\nB\nc\nd"),
            ("\u{17e}\r\nb\r\n", "b\r\n\u{17e}"),
            ("a\n", ""),
        ] {
            let mut s = old.to_string();
            for (r, t) in line_edits(old, new).into_iter().rev() {
                s.replace_range(r, &t);
            }
            assert_eq!(s, new);
        }
    }
}
