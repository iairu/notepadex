//! Who belongs to a channel. Every member has a key pair of their own, made
//! on their computer for this channel alone, and the one who made the
//! channel is known to all by theirs, the *root*. Somebody is a member when
//! the root signed their key, or a member did: whoever is there can let
//! somebody in. Only the root can sign that somebody is removed, which
//! counts for good; what the removed one signed counts no more, so the root
//! signs the others anew ([`Guard::remove`]).
//!
//! No server has the list. Members give each other what they know when they
//! meet ([`State`]), and as everything in it is signed and only ever added
//! to, all end up with the same, whoever told them ([`Guard::merge`]).
//!
//! When two connect, each signs what only this connection has (the hash of
//! its handshake), so nobody can pass on the proof of somebody else.
//!
//! An invitation ([`Ticket`]) only lets one ask to be let in, and expires.

use crate::secure::{random, Secret};
use crate::wire::clean_name;
use ed25519_dalek::{Signature, Signer, SigningKey, VerifyingKey};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::time::Duration;
use web_time::{SystemTime, UNIX_EPOCH};

pub type Key = [u8; 32];

/// The most members of a channel.
const MAX_MEMBERS: usize = 256;
/// The most signatures, removals and invitations that are kept.
const MAX_ENTRIES: usize = 4 * MAX_MEMBERS;
const MAX_REMOVALS: usize = 4096;
const MAX_TICKETS: usize = 64;
/// The secrets of the channel that are remembered: members who were away
/// when it changed come with an earlier one.
const SECRETS: usize = 4;
/// So long after its end, an invitation is still told to have expired.
const REMEMBERED: u64 = 30 * 24 * 3600;

/// Somebody signed that `key` is a member.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entry {
    pub key: Key,
    pub by: Key,
    /// What they called themselves (not signed: for people only).
    pub name: String,
    sig: Vec<u8>,
}

/// The root signed that `key` is a member no more.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Removal {
    key: Key,
    sig: Vec<u8>,
}

/// What members connect with; there is a new one after each removal.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Epoch {
    n: u32,
    secret: Secret,
    sig: Vec<u8>,
}

/// An invitation: whoever has it may ask to be let in.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Ticket {
    pub secret: Secret,
    /// In seconds since 1970.
    until: u64,
    void: bool,
}

/// What the members tell each other.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct State {
    /// By key.
    entries: Vec<Entry>,
    removals: Vec<Removal>,
    /// The newest first.
    secrets: Vec<Epoch>,
    tickets: Vec<Ticket>,
}

impl From<Entry> for State {
    fn from(entry: Entry) -> State {
        State {
            entries: vec![entry],
            ..State::default()
        }
    }
}

impl State {
    /// Without what is not signed: for what a stranger says.
    pub(crate) fn signed_only(mut self) -> State {
        self.tickets.clear();
        self
    }

    /// Without the newest secret, for one who must not get it.
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn without_newest(mut self) -> State {
        self.secrets.drain(..1.min(self.secrets.len()));
        self.signed_only()
    }
}

/// Shows on a connection who one is.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Proof {
    pub key: Key,
    sig: Vec<u8>,
    /// The signatures from the root down to this key.
    chain: Vec<Entry>,
}

/// What somebody who was invited has until they are let in.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Asked {
    pub secret: Secret,
    /// The room at the relay.
    pub room: Option<[u8; 16]>,
}

/// Whether a secret that somebody connects with lets them ask.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Pass {
    /// It is the members' own.
    Member,
    Until(u64),
    Void,
}

/// The members as one of them knows them, and that one's own key.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Guard {
    /// The channel.
    id: [u8; 16],
    root: Key,
    /// The private key.
    seed: [u8; 32],
    state: State,
    /// The invitation, for one who is no member yet.
    pub asked: Option<Asked>,
}

pub(crate) fn now() -> u64 {
    let t = SystemTime::now().duration_since(UNIX_EPOCH);
    t.unwrap_or_default().as_secs()
}

fn verify(key: &Key, message: &[u8], sig: &[u8]) -> bool {
    let (Ok(key), Ok(sig)) = (VerifyingKey::from_bytes(key), Signature::from_slice(sig)) else {
        return false;
    };
    key.verify_strict(message, &sig).is_ok()
}

/// What both sides of a connection can show, so that the one who asks and
/// the one who answers can compare it: it is another one each time.
pub fn code(hash: &[u8; 32], key: &Key) -> String {
    let mut h = Sha256::new();
    h.update(b"NotepadEX channel code\0");
    h.update(hash);
    h.update(key);
    let h = h.finalize();
    let n = u32::from_be_bytes(std::array::from_fn(|i| h[i])) % 1_000_000;
    format!("{:03} {:03}", n / 1000, n % 1000)
}

impl Guard {
    /// For a new channel, made by `name`.
    pub fn found(id: [u8; 16], name: &str) -> Guard {
        let seed = random();
        let mut g = Guard {
            id,
            root: SigningKey::from_bytes(&seed).verifying_key().to_bytes(),
            seed,
            state: State::default(),
            asked: None,
        };
        // (so that the others know the name)
        let own = g.certify(g.root, name);
        g.state.entries.push(own);
        g.next_secret();
        g
    }

    /// For somebody who was invited.
    pub fn invited(id: [u8; 16], root: Key, asked: Asked) -> Guard {
        Guard {
            id,
            root,
            seed: random(),
            state: State::default(),
            asked: Some(asked),
        }
    }

    fn message(&self, what: &str, parts: &[&[u8]]) -> Vec<u8> {
        // every part but the last has a length of its own kind
        let mut m = format!("NotepadEX channel {what}\0").into_bytes();
        m.extend_from_slice(&self.id);
        parts.iter().for_each(|p| m.extend_from_slice(p));
        m
    }

    fn sign(&self, message: &[u8]) -> Vec<u8> {
        let key = SigningKey::from_bytes(&self.seed);
        key.sign(message).to_bytes().to_vec()
    }

    pub fn key(&self) -> Key {
        SigningKey::from_bytes(&self.seed)
            .verifying_key()
            .to_bytes()
    }

    pub fn root(&self) -> Key {
        self.root
    }

    pub fn state(&self) -> &State {
        &self.state
    }

    /// This one made the channel.
    pub fn is_root(&self) -> bool {
        self.key() == self.root
    }

    // ----- the members ------------------------------------------------------

    fn is_removed(&self, key: &Key) -> bool {
        self.state.removals.iter().any(|r| r.key == *key)
    }

    /// All members, and whose signature makes them one.
    fn valid(&self) -> BTreeMap<Key, Key> {
        let mut all = BTreeMap::from([(self.root, self.root)]);
        loop {
            let before = all.len();
            for e in &self.state.entries {
                if all.contains_key(&e.by) && !all.contains_key(&e.key) && !self.is_removed(&e.key)
                {
                    all.insert(e.key, e.by);
                }
            }
            if all.len() == before {
                return all;
            }
        }
    }

    pub fn has(&self, key: &Key) -> bool {
        self.valid().contains_key(key)
    }

    pub fn is_member(&self) -> bool {
        self.has(&self.key())
    }

    pub fn is_full(&self) -> bool {
        self.valid().len() >= MAX_MEMBERS
    }

    /// The members with the names they gave.
    pub fn members(&self) -> Vec<(Key, String)> {
        let name = |key: &Key| {
            let mut of = self.state.entries.iter().filter(|e| e.key == *key);
            of.find(|e| !e.name.is_empty()).map(|e| e.name.clone())
        };
        self.valid()
            .into_keys()
            .map(|k| (k, name(&k).unwrap_or_else(|| "Member".into())))
            .collect()
    }

    /// Signs that somebody is a member.
    pub fn certify(&self, key: Key, name: &str) -> Entry {
        Entry {
            key,
            by: self.key(),
            name: clean_name(name, "Member"),
            sig: self.sign(&self.message("member", &[&key])),
        }
    }

    /// Sends somebody away for good, for the root: the channel gets a new
    /// secret, and invitations made before let nobody ask any more.
    pub fn remove(&mut self, key: Key) {
        if !self.is_root() || key == self.root || self.is_removed(&key) {
            return;
        }
        // those whom the removed one let in stay
        let stay = self.members().into_iter().filter(|m| m.0 != key);
        let anew: Vec<Entry> = stay.map(|(k, name)| self.certify(k, &name)).collect();
        let sig = self.sign(&self.message("removal", &[&key]));
        self.state.entries = anew;
        self.state.removals.push(Removal { key, sig });
        self.state.removals.sort_by_key(|r| r.key);
        self.void_tickets();
        self.next_secret();
    }

    /// The root removed this one.
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn is_expelled(&self) -> bool {
        self.is_removed(&self.key())
    }

    /// One was removed: what one had is worth nothing, and an invitation
    /// starts from the beginning. False when nobody proved it.
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn expelled(&mut self) -> bool {
        let out = self.is_expelled();
        if out {
            self.seed = random();
            self.state = State::default();
            self.asked = None;
        }
        out
    }

    /// Takes in what somebody else knows; whoever that is, only what is
    /// signed counts (but for tickets, which only let people ask). True
    /// when something was new.
    pub fn merge(&mut self, new: State) -> bool {
        let before = self.state.clone();
        for r in new.removals {
            let known = self.is_removed(&r.key) || r.key == self.root;
            if !known
                && self.state.removals.len() < MAX_REMOVALS
                && verify(&self.root, &self.message("removal", &[&r.key]), &r.sig)
            {
                self.state.removals.push(r);
            }
        }
        for mut e in new.entries.into_iter().take(MAX_ENTRIES) {
            if !e.name.is_empty() {
                e.name = clean_name(&e.name, "Member");
            }
            let same = |o: &&mut Entry| (o.key, o.by) == (e.key, e.by);
            if let Some(o) = self.state.entries.iter_mut().find(same) {
                if o.name.is_empty() {
                    o.name = e.name;
                }
            } else if self.state.entries.len() < MAX_ENTRIES
                && !self.is_removed(&e.key)
                && !self.is_removed(&e.by)
                && verify(&e.by, &self.message("member", &[&e.key]), &e.sig)
            {
                self.state.entries.push(e);
            }
        }
        self.tidy_entries();
        self.state.removals.sort_by_key(|r| r.key);
        for s in new.secrets.into_iter().take(SECRETS) {
            let known = self.state.secrets.contains(&s);
            if !known && verify(&self.root, &self.epoch(s.n, &s.secret), &s.sig) {
                self.state.secrets.push(s);
            }
        }
        self.state
            .secrets
            .sort_by_key(|s| std::cmp::Reverse((s.n, s.secret)));
        self.state.secrets.truncate(SECRETS);
        for t in new.tickets.into_iter().take(MAX_TICKETS) {
            match self.state.tickets.iter_mut().find(|o| o.secret == t.secret) {
                Some(o) => {
                    o.void |= t.void;
                    o.until = o.until.max(t.until);
                }
                None => self.state.tickets.push(t),
            }
        }
        self.tidy_tickets();
        self.state != before
    }

    /// Drops the signatures that count for nothing: of those who are no
    /// members, and others where there is the root's own.
    fn tidy_entries(&mut self) {
        let valid = self.valid();
        let root = self.root;
        let all = &mut self.state.entries;
        let by_root: Vec<Key> = all.iter().filter(|e| e.by == root).map(|e| e.key).collect();
        all.retain(|e| {
            valid.contains_key(&e.key)
                && valid.contains_key(&e.by)
                && (e.by == root || !by_root.contains(&e.key))
        });
        all.sort_by_key(|e| (e.key, e.by));
    }

    // ----- the secrets ------------------------------------------------------

    fn epoch(&self, n: u32, secret: &Secret) -> Vec<u8> {
        self.message("secret", &[&n.to_be_bytes(), secret])
    }

    fn next_secret(&mut self) {
        let n = self.state.secrets.first().map_or(0, |s| s.n + 1);
        let secret = random();
        let sig = self.sign(&self.epoch(n, &secret));
        self.state.secrets.insert(0, Epoch { n, secret, sig });
        self.state.secrets.truncate(SECRETS);
    }

    /// What members connect with now, and before the last removals.
    pub fn secrets(&self) -> impl Iterator<Item = Secret> + '_ {
        self.state.secrets.iter().map(|s| s.secret)
    }

    /// What this one connects with. None for somebody who needs an
    /// invitation first.
    pub fn entrance(&self) -> Option<Secret> {
        match &self.asked {
            Some(a) if !self.is_member() => Some(a.secret),
            _ if self.is_member() => self.secrets().next(),
            _ => None,
        }
    }

    /// Everything that somebody may connect with.
    pub(crate) fn passes(&self) -> Vec<(Secret, Pass)> {
        let members = self.secrets().map(|s| (s, Pass::Member));
        let tickets = self.state.tickets.iter().map(|t| match t.void {
            true => (t.secret, Pass::Void),
            false => (t.secret, Pass::Until(t.until)),
        });
        members.chain(tickets).collect()
    }

    // ----- invitations ------------------------------------------------------

    /// The invitation to give to somebody, which lasts this long from now
    /// on.
    pub fn ticket(&mut self, lifetime: Duration) -> Ticket {
        let now = now();
        let until = now + lifetime.as_secs();
        let all = &mut self.state.tickets;
        // one that was to last longer is not made shorter: it is out there
        let fits = |t: &&mut Ticket| !t.void && t.until > now && t.until <= until;
        let found = all.iter_mut().filter(fits).max_by_key(|t| t.until);
        let ticket = match found {
            Some(t) => {
                t.until = until;
                t.clone()
            }
            None => {
                let t = Ticket {
                    secret: random(),
                    until,
                    void: false,
                };
                all.push(t.clone());
                t
            }
        };
        self.tidy_tickets();
        ticket
    }

    /// Invitations made so far let nobody ask any more.
    pub fn void_tickets(&mut self) {
        self.state.tickets.iter_mut().for_each(|t| t.void = true);
    }

    /// How long the longest invitation still lets people ask.
    pub fn tickets_left(&self) -> Option<Duration> {
        let open = self.state.tickets.iter().filter(|t| !t.void);
        let left = open.map(|t| t.until.saturating_sub(now())).max()?;
        (left > 0).then(|| Duration::from_secs(left))
    }

    fn tidy_tickets(&mut self) {
        let now = now();
        let all = &mut self.state.tickets;
        all.retain(|t| t.until.saturating_add(REMEMBERED) > now);
        all.sort_by_key(|t| (std::cmp::Reverse(t.until), t.secret));
        all.truncate(MAX_TICKETS);
    }

    // ----- on a connection --------------------------------------------------

    fn claim(&self, hash: &[u8; 32], hub: bool) -> Vec<u8> {
        self.message(if hub { "hub" } else { "guest" }, &[hash])
    }

    /// Shows who one is on the connection with this hash.
    pub(crate) fn prove(&self, hash: &[u8; 32], hub: bool) -> Proof {
        let (key, valid) = (self.key(), self.valid());
        let mut chain = Vec::new();
        let mut at = key;
        while at != self.root {
            let Some(by) = valid.get(&at) else {
                chain.clear();
                break;
            };
            let entry = self
                .state
                .entries
                .iter()
                .find(|e| e.key == at && e.by == *by);
            chain.extend(entry.cloned().map(|e| Entry {
                // it is not known yet who gets this
                name: String::new(),
                ..e
            }));
            at = *by;
        }
        Proof {
            key,
            sig: self.sign(&self.claim(hash, hub)),
            chain,
        }
    }

    /// Whether the other side has the key it names; not whether that is a
    /// member's.
    pub(crate) fn check(&self, p: &Proof, hash: &[u8; 32], hub: bool) -> bool {
        p.chain.len() <= MAX_MEMBERS && verify(&p.key, &self.claim(hash, hub), &p.sig)
    }

    /// Takes in how somebody became a member. True when that was new.
    pub(crate) fn learn(&mut self, p: &Proof) -> bool {
        self.merge(State {
            entries: p.chain.clone(),
            ..State::default()
        })
    }

    /// The proof that somebody was removed, for them.
    pub(crate) fn removal(&self, key: &Key) -> Option<State> {
        let r = self.state.removals.iter().find(|r| r.key == *key)?;
        Some(State {
            removals: vec![r.clone()],
            ..State::default()
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HOUR: Duration = Duration::from_secs(3600);

    fn guest(of: &Guard) -> Guard {
        let asked = Asked {
            secret: [0; 16],
            room: None,
        };
        Guard::invited(of.id, of.root, asked)
    }

    /// `by` lets in somebody new, who then knows what `by` does.
    fn let_in(by: &mut Guard, name: &str) -> Guard {
        let mut g = guest(by);
        assert!(!g.is_member() && !by.has(&g.key()));
        let entry = by.certify(g.key(), name);
        assert!(by.merge(entry.into()));
        assert!(g.merge(by.state.clone()) && g.is_member());
        g
    }

    #[test]
    fn members_let_others_in_and_only_the_root_removes() {
        let mut ann = Guard::found([1; 16], "Ann");
        let mut bob = let_in(&mut ann, "Bob");
        let mut cleo = let_in(&mut bob, "Cleo");
        let mut dan = let_in(&mut cleo, "Dan");
        // Ann hears of them
        ann.merge(dan.state.clone());
        assert_eq!(ann.members().len(), 4);
        // not the root's to do for others
        let secret = ann.secrets().next().unwrap();
        cleo.remove(bob.key());
        assert!(cleo.has(&bob.key()) && cleo.secrets().next() == Some(secret));

        ann.remove(bob.key());
        assert_ne!(ann.secrets().next(), Some(secret));
        // whom Bob let in stays, wherever the news comes from
        dan.merge(ann.state.clone());
        cleo.merge(dan.state.clone());
        assert_eq!(cleo.state, ann.state);
        assert!(cleo.is_member() && dan.is_member() && !cleo.has(&bob.key()));
        // what Bob knows or signs brings him back nowhere
        let eve = let_in(&mut bob, "Eve");
        for state in [bob.state.clone(), eve.state.clone()] {
            assert!(!cleo.merge(state));
        }
        assert!(!cleo.has(&eve.key()) && !cleo.has(&bob.key()));
        // Bob believes only the root's word that he is out
        assert!(!bob.expelled());
        bob.merge(cleo.removal(&bob.key()).unwrap());
        assert!(!bob.is_member() && bob.expelled() && bob.entrance().is_none());
    }

    #[test]
    fn nothing_unsigned_or_of_another_channel_counts() {
        let mut ann = Guard::found([1; 16], "Ann");
        let bob = let_in(&mut ann, "Bob");
        let stranger = guest(&ann);
        let before = ann.state.clone();
        // signed by nobody who belongs here
        let own = stranger.certify(stranger.key(), "Eve");
        // Bob's signature on another key
        let mut forged = bob.certify(bob.key(), "Bob");
        forged.key = stranger.key();
        // a removal and a secret that Bob signed
        let key = ann.key();
        let removals = [key, bob.key()].map(|key| Removal {
            key,
            sig: bob.sign(&bob.message("removal", &[&key])),
        });
        let secret = Epoch {
            n: 9,
            secret: [9; 16],
            sig: bob.sign(&bob.epoch(9, &[9; 16])),
        };
        assert!(!ann.merge(State {
            entries: vec![own, forged],
            removals: removals.to_vec(),
            secrets: vec![secret],
            tickets: vec![],
        }));
        assert_eq!(ann.state, before);
        // the same key pair, another channel
        let mut other = Guard::found([2; 16], "Ann");
        other.seed = ann.seed;
        other.root = ann.root;
        let entry = other.certify(stranger.key(), "Eve");
        ann.merge(entry.into());
        assert!(!ann.has(&stranger.key()));
    }

    #[test]
    fn a_proof_is_good_on_its_connection_only() {
        let mut ann = Guard::found([1; 16], "Ann");
        let mut bob = let_in(&mut ann, "Bob");
        let old = ann.clone();
        let cleo = let_in(&mut bob, "Cleo");
        let p = cleo.prove(&[7; 32], false);
        let mut ann = old;
        assert!(ann.check(&p, &[7; 32], false));
        assert!(!ann.check(&p, &[8; 32], false) && !ann.check(&p, &[7; 32], true));
        // the chain shows somebody who has not heard of Cleo
        assert!(!ann.has(&cleo.key()));
        assert!(ann.learn(&p) && ann.has(&cleo.key()));
        assert_eq!(p.chain.len(), 2);
        assert!(p.chain.iter().all(|e| e.name.is_empty()));
    }

    #[test]
    fn invitations_last_as_long_as_they_should() {
        let mut ann = Guard::found([1; 16], "Ann");
        assert_eq!(ann.tickets_left(), None);
        let day = ann.ticket(24 * HOUR);
        // a shorter one is another one, and copied again it is the same
        let hour = ann.ticket(HOUR);
        assert_ne!(day.secret, hour.secret);
        // (which lasts an hour from then on)
        let again = ann.ticket(HOUR);
        assert_eq!(again.secret, hour.secret);
        let hour = again;
        let mut bob = let_in(&mut ann, "Bob");
        assert!(bob
            .passes()
            .contains(&(hour.secret, Pass::Until(hour.until))));
        assert!(bob.tickets_left().unwrap() > 23 * HOUR);
        bob.void_tickets();
        // made void once, they stay so
        ann.merge(bob.state.clone());
        bob.merge(ann.state.clone());
        for g in [&ann, &bob] {
            assert!(g.passes().contains(&(day.secret, Pass::Void)));
            assert_eq!(g.tickets_left(), None);
        }
        assert_ne!(ann.ticket(HOUR).secret, hour.secret);
    }
}
