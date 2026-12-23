//! What the participants send each other, and its form in bytes.

use nex_core::clock::{Global, Lamport};
use nex_core::text::{self, EditOperation, FullOffset, ReplicaId};
use serde::{Deserialize, Serialize};
use std::sync::Arc;

/// Goes up when the messages change: both sides must speak the same.
pub const PROTOCOL: u16 = 1;

/// A participant: also the replica id of their edits.
pub type PersonId = u16;
/// The number of the person who shares. Numbers below are the text
/// buffer's own.
pub const HOST: PersonId = 8;
/// A shared document of the session.
pub type DocId = u32;
/// The last edit of each participant that a side has.
pub type Version = Vec<(PersonId, u32)>;

/// An edit of a document, made on the text as of `version`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Op {
    pub by: PersonId,
    pub time: u32,
    pub version: Version,
    /// Ranges of the text with everything ever deleted, and what replaces
    /// them.
    pub edits: Vec<(u64, u64, String)>,
}

pub fn version_of(v: &Global) -> Version {
    v.iter()
        .filter(|t| t.value > 0)
        .map(|t| (t.replica_id.as_u16(), t.value))
        .collect()
}

pub fn lamport(by: PersonId, time: u32) -> Lamport {
    Lamport {
        value: time,
        replica_id: ReplicaId::new(by),
    }
}

impl Op {
    /// None for an undo: shared documents only ever get edits.
    pub fn from_text(op: &text::Operation) -> Option<Op> {
        let text::Operation::Edit(e) = op else {
            return None;
        };
        Some(Op {
            by: e.timestamp.replica_id.as_u16(),
            time: e.timestamp.value,
            version: version_of(&e.version),
            edits: e
                .ranges
                .iter()
                .zip(&e.new_text)
                .map(|(r, t)| (r.start.0 as u64, r.end.0 as u64, t.to_string()))
                .collect(),
        })
    }

    pub fn into_text(self) -> text::Operation {
        let (mut ranges, mut new_text) = (Vec::new(), Vec::<Arc<str>>::new());
        for (a, b, t) in self.edits {
            ranges.push(FullOffset(a as usize)..FullOffset(b as usize));
            new_text.push(t.into());
        }
        text::Operation::Edit(EditOperation {
            timestamp: lamport(self.by, self.time),
            version: self.version.iter().map(|&(r, v)| lamport(r, v)).collect(),
            ranges,
            new_text,
        })
    }

    /// Whether the ranges are in order.
    pub fn well_formed(&self) -> bool {
        let mut end = 0;
        self.edits.iter().all(|&(a, b, _)| {
            let ok = a >= end && b >= a;
            end = b;
            ok
        })
    }
}

/// A position that stays with the text around it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Place {
    pub by: PersonId,
    pub time: u32,
    pub offset: u32,
    /// Stays with the character after it, not the one before.
    pub right: bool,
}

/// A selection: where it began, and the caret.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Sel {
    pub anchor: Place,
    pub caret: Place,
}

/// What a document is called and how it is written.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DocInfo {
    pub name: String,
    /// "crlf", "lf" or "cr".
    pub eol: String,
    /// The language chosen for it, when not the one of its name.
    pub language: Option<String>,
}

/// A document as a participant gets it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DocState {
    pub id: DocId,
    pub info: DocInfo,
    /// The text when it was shared; None for somebody who is back and has
    /// it already.
    pub base: Option<String>,
    /// The edits since then (that the participant does not have).
    pub ops: Vec<Op>,
    /// What the hub has: somebody who is back sends what it lacks.
    pub version: Version,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PersonInfo {
    pub id: PersonId,
    pub name: String,
    /// The one who shares.
    pub host: bool,
    /// The connection is gone; they may come back.
    pub away: bool,
}

/// Somebody whose connection dropped comes back.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Resume {
    pub token: [u8; 16],
    pub docs: Vec<(DocId, Version)>,
}

/// From a participant to the hub.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum ToHub {
    /// First of all.
    Hello {
        protocol: u16,
        name: String,
        resume: Option<Resume>,
    },
    Op(DocId, Op),
    /// Where the participant is (None: in none of the shared documents).
    Cursor(Option<DocId>, Vec<Sel>),
    /// Leaves for good.
    Bye,
    /// Still there.
    Ping,
}

/// From the hub to a participant.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum ToPeer {
    Welcome {
        you: PersonId,
        token: [u8; 16],
        can_edit: bool,
        people: Vec<PersonInfo>,
        /// Every document of the session; the states follow.
        docs: Vec<DocId>,
    },
    Opened(DocState),
    Closed(DocId),
    Person(PersonInfo),
    Left(PersonId),
    Op(DocId, Op),
    Cursor(PersonId, Option<DocId>, Vec<Sel>),
    /// The session is over for the participant, and why.
    Ended(String),
    Ping,
}

pub fn encode<T: Serialize>(message: &T) -> Vec<u8> {
    postcard::to_stdvec(message).expect("messages are plain data")
}

pub fn decode<T: for<'a> Deserialize<'a>>(bytes: &[u8]) -> Option<T> {
    postcard::from_bytes(bytes).ok()
}

/// A name as others may see it: one line, not too long, no control
/// characters.
pub fn clean_name(name: &str, fallback: &str) -> String {
    let clean: String = name
        .chars()
        .filter(|c| !c.is_control() && !matches!(c, '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}'))
        .take(40)
        .collect();
    let clean = clean.trim();
    if clean.is_empty() {
        fallback.to_string()
    } else {
        clean.to_string()
    }
}

/// The name of somebody else's document: never a path.
pub fn clean_file_name(name: &str) -> String {
    let last = name.rsplit(['/', '\\']).next().unwrap_or_default();
    let clean: String = last
        .chars()
        .map(|c| if "<>:\"|?*".contains(c) { '_' } else { c })
        .collect();
    let clean = clean_name(clean.trim_matches('.'), "shared");
    // ".gitignore" keeps its dot
    if last.starts_with('.') && !last.starts_with("..") {
        format!(".{clean}")
    } else {
        clean
    }
}
