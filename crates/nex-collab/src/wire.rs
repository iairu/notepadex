//! What the participants send each other, and its form in bytes.

use crate::members::{Entry, Key, Proof, State};
use nex_core::clock::{Global, Lamport};
use nex_core::text::{self, EditOperation, FullOffset, ReplicaId};
use serde::{Deserialize, Serialize};
use std::net::IpAddr;
use std::sync::Arc;

/// Goes up when the messages change: both sides must speak the same.
pub const PROTOCOL: u16 = 6;
/// The oldest one a hub still takes: it lacks shared folders, whose
/// messages come last in the enums below and are not sent to such a guest.
pub const OLDEST: u16 = 1;
/// The first one with shared folders.
pub const WITH_FOLDERS: u16 = 2;
/// The first one with voice calls and channels.
pub const WITH_CALLS: u16 = 3;
/// The first one whose guests create, rename and delete files, and see a
/// shared terminal.
pub const WITH_TERMINAL: u16 = 4;
/// The first one that is told when it has to wait to be let in.
pub const WITH_WAITING: u16 = 5;
/// The first one with shared screens.
pub const WITH_SCREENS: u16 = 6;

/// Somebody who asks to be let in, and has no number yet.
pub type KnockId = u64;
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

/// A shared folder as the others see it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectInfo {
    pub name: String,
    /// The paths of its files from the folder on, with `/`, sorted.
    pub files: Vec<String>,
    /// It has more files than are listed.
    pub cut: bool,
    /// Its folders without a file, sorted. They travel on their own
    /// ([`ToPeer::Folders`]): older guests know a project without them.
    #[serde(skip)]
    pub empty: Vec<String>,
}

/// A terminal of the one who shares, as the others see it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TerminalInfo {
    /// Another one than before has another number.
    pub id: u32,
    pub name: String,
    pub rows: u16,
    pub cols: u16,
    /// The others can type in it, not only watch.
    pub typing: bool,
}

/// A search in the files of the shared folder.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Query {
    pub text: String,
    pub case: bool,
    pub word: bool,
    pub regex: bool,
}

/// A line that a search found.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Found {
    pub path: String,
    /// Counted from 0.
    pub line: u32,
    /// The line, or the part of a long one around the hit.
    pub text: String,
    /// The bytes of `text` that were looked for.
    pub hit: (u32, u32),
}

/// What somebody wants of the shared folder.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Ask {
    /// To have this file among the documents.
    Open(String),
    /// Closed a file again.
    Close(DocId),
    /// To have it written to the disk of the one who shares.
    Save(DocId),
    /// Takes the place of the search before.
    Search(Query),
    StopSearch,
    /// Makes an empty file, and the folders on the way to it.
    NewFile(String),
    NewFolder(String),
    /// Gives a file or a folder another path in the shared folder.
    Rename(String, String),
    /// Moves a file or a folder to the trash of the one who shares.
    Delete(String),
}

impl Ask {
    /// Whether only those who can edit may ask it.
    pub fn changes(&self) -> bool {
        matches!(
            self,
            Ask::Save(_) | Ask::NewFile(_) | Ask::NewFolder(_) | Ask::Rename(..) | Ask::Delete(_)
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Answer {
    /// The file is this document; its state came before.
    Opened(DocId),
    Saved(DocId),
    /// Some more of what a search finds.
    Found(Vec<Found>),
    /// The search is over; whether it stopped at its limit.
    Searched(bool),
    /// It could not be done, and why.
    Failed(String),
    /// The file or folder was made, renamed or deleted.
    Done,
}

/// How somebody takes part in a voice call.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CallInfo {
    /// Their microphone is off.
    pub muted: bool,
    /// They hear nobody.
    pub deafened: bool,
}

/// A screen that somebody shows, as it is sent: large ones are made smaller
/// before.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScreenInfo {
    /// Another one than before, or another size, has another number.
    pub id: u32,
    pub width: u32,
    pub height: u32,
}

/// A square of a screen has so many pixels on each side, unless the edge
/// cuts it.
pub const TILE: u32 = 128;
/// The most pixels of a screen in one direction, and in all.
pub const MAX_SIDE: u32 = 4096;
pub const MAX_PIXELS: u32 = 2560 * 1600;
/// The largest square, in bytes.
pub const MAX_TILE: usize = 60 << 10;

impl ScreenInfo {
    /// How many squares it has.
    pub fn tiles(&self) -> u32 {
        self.width.div_ceil(TILE) * self.height.div_ceil(TILE)
    }

    pub fn is_sane(&self) -> bool {
        let side = 1..=MAX_SIDE;
        side.contains(&self.width)
            && side.contains(&self.height)
            && self.width * self.height <= MAX_PIXELS
    }
}

/// A square of a screen as it is now (crate nex-screen).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Tile {
    /// Counted from the top left, line by line.
    pub at: u16,
    pub data: Vec<u8>,
}

/// A session that somebody shows to a channel.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Posting {
    /// Its invitation.
    pub invitation: String,
    /// What is shared there.
    pub about: String,
}

/// The text of a channel's notes at some time, by its hash, and the text
/// itself for the last few.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Mark {
    pub hash: u64,
    pub text: Option<String>,
}

/// The notes of a channel as one member has them, and what they were at
/// times when others had the same.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Notes {
    pub text: String,
    /// The oldest first.
    pub marks: Vec<Mark>,
}

/// What lets people into a channel ([`crate::channel`]).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Keys {
    pub secret: [u8; 16],
    /// The hash of what only the one who made the channel knows.
    pub seal: [u8; 16],
}

/// Somebody who asks to be let into a channel.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Applicant {
    pub id: KnockId,
    /// The name they gave.
    pub name: String,
    pub key: Key,
    /// They see the same one ([`crate::members::code`]).
    pub code: String,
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
    /// Something about the shared folder; the number is in the answer.
    Ask(u32, Ask),
    /// Takes part in the voice call, or no longer.
    Call(Option<CallInfo>),
    /// A piece of what the participant says (crate nex-voice).
    Voice(Vec<u8>),
    // the rest is for channels only
    /// Shows a session to the channel, or no longer.
    Post(Option<Posting>),
    /// The notes this member had before.
    Bring(Notes),
    /// Where this member can be reached.
    Reach(Vec<IpAddr>),
    /// The one who made the channel sends somebody away: the channel gets
    /// new keys. The first field is what the seal is the hash of.
    Rekey([u8; 16], PersonId, Keys),
    // of the shared terminal
    /// Asks for what is on it, and for all that it writes from then on.
    Watch,
    /// What the participant types in it.
    Type(Vec<u8>),
    // of channels whose members have keys of their own
    /// Before Hello: who this is.
    Prove(Proof),
    /// What this member knows of the others.
    Know(State),
    /// Lets in somebody who waits for it, or sends them away.
    Admit(KnockId, Option<Entry>),
    // of shared screens
    /// Shows a screen, or no longer.
    Screen(Option<ScreenInfo>),
    /// What changed on the screen with this number. The hub answers each
    /// with [`ToPeer::Took`].
    Tiles(u32, Vec<Tile>),
    /// Wants to see the screen of this person, or none.
    See(Option<PersonId>),
    /// Has shown one more [`ToPeer::Tiles`].
    Seen,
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
    /// The folder that is shared, or that it no longer is.
    Project(Option<ProjectInfo>),
    /// The document is this file of the shared folder. When true, it opens
    /// only for those who ask for it; this comes before the document then.
    Located(DocId, String, bool),
    Answer(u32, Answer),
    /// To the one who shares only: what somebody asks for.
    Asked(PersonId, u32, Ask),
    Call(PersonId, Option<CallInfo>),
    Voice(PersonId, Vec<u8>),
    Posted(PersonId, Option<Posting>),
    /// Everybody has the document as of this version, or will.
    Marked(DocId, Version),
    /// To the one who holds the channel open only.
    Brought(PersonId, Notes),
    /// Where the members can be reached.
    Reach(Vec<IpAddr>),
    Rekeyed(Keys),
    /// The empty folders of the project that came just before.
    Folders(Vec<String>),
    /// The terminal that is shared, or that none is any more.
    Terminal(Option<TerminalInfo>),
    /// What it writes.
    Output(Vec<u8>),
    /// To the one who shares only: somebody wants to see the terminal.
    Watches(PersonId),
    /// The same: somebody types in it.
    Typed(PersonId, Vec<u8>),
    /// To somebody who said Hello: the one who shares is being asked
    /// whether to let them in.
    Waiting,
    /// To the one who shares only: all who wait to be let in, with the
    /// names they gave, the first one first.
    Knocks(Vec<(KnockId, String)>),
    // of channels whose members have keys of their own
    /// What is known of the members. The first one has the proof that the
    /// hub is one, and comes before Welcome.
    Know(Option<Proof>, State),
    /// The keys of those who are there.
    Who(Vec<(PersonId, Key)>),
    /// All who wait to be let in: any member can do that.
    Asking(Vec<Applicant>),
    // of shared screens
    /// Somebody shows a screen, or no longer.
    Screen(PersonId, Option<ScreenInfo>),
    /// What changed on the screen with this number of that person. Each is
    /// answered with [`ToHub::Seen`].
    Tiles(PersonId, u32, Vec<Tile>),
    /// To the one who shows a screen: whether anybody looks at it.
    Wanted(bool),
    /// The same: the hub has one more [`ToHub::Tiles`].
    Took,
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

/// The most files of a shared folder that are listed.
pub const MAX_FILES: usize = 20_000;

/// The files of somebody else's folder, fit to be shown.
pub fn clean_project(mut p: ProjectInfo) -> ProjectInfo {
    p.name = clean_file_name(&p.name);
    p.files = clean_paths(p.files);
    p
}

/// The paths of somebody else's folder, fit to be shown.
pub fn clean_paths(mut paths: Vec<String>) -> Vec<String> {
    paths.truncate(MAX_FILES);
    paths.retain(|f| f.len() <= 1024 && !f.is_empty() && !f.chars().any(char::is_control));
    paths
}

/// The most that is typed in a shared terminal at once: more is cut into
/// several messages.
pub const MAX_TYPED: usize = 16 << 10;
