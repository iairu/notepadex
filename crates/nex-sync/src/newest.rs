//! The newest state of the encrypted cloud, as far as this device knows it.
//!
//! Encryption keeps the service from reading and changing files. It does
//! not keep it from handing out an old version of one, or from leaving one
//! out. So with encryption on:
//!
//! * Each device notes what it saw: which content each file had last, and
//!   which ones it had before ([`Seen`]).
//! * The devices keep a sealed record of their changes in the cloud,
//!   `/encrypted/v1/changes/v1` ([`Record`]s). It has a number that only
//!   grows. A deletion has to be in it to be believed, and so has the
//!   return of a content that a file had before ("undo"). A content nobody
//!   has seen is new, and needs no record.
//!
//! What the record does not explain is a [`Suspect`]: the engine leaves it
//! alone, so that nothing here is closed, deleted or replaced because of
//! it. Usually the record arrives a moment later. After [`GRACE_MS`] the
//! user is told, and decides (`engine/held.rs`).
//!
//! What this cannot notice: a change that the service hides together with
//! the record of it, from a device that has seen neither.
//!
//! Hashes are the ones the service reports, shortened. Paths are those of
//! the engine, as [`crypt::fold`] writes them.

use crate::crypt;
use crate::hash::hex;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};

/// Where the record is. Its name is not a sealed one, so versions that do
/// not know it ignore it.
pub(crate) const LOG_PATH: &str = "/encrypted/v1/changes/v1";
/// What it is sealed as: no path looks like this.
pub(crate) const LOG: &str = "changes";

/// A file that is not as it should be is reported after this long: the
/// record of a change comes after the change, and listings can lag behind.
pub(crate) const GRACE_MS: u64 = 120_000;
/// Changes that every device takes for new anyway are recorded this often.
const LAZY_MS: u64 = 30_000;
/// So many earlier contents of a file are remembered.
const MAX_OLD: usize = 64;
/// Deletions are remembered for this many days.
const KEEP_DAYS: u64 = 180;
const MAX_RECORDS: usize = 20_000;
/// With more files than this, the notes are not saved at every change.
const MANY: usize = 2_000;
const DAY_MS: u64 = 24 * 3600 * 1000;

/// What a device last did to a file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Record {
    /// The number the record as a whole had when this came in.
    n: u64,
    /// The content it has since; `None`: it was deleted, with everything
    /// in it if it is a folder.
    #[serde(rename = "h", default, skip_serializing_if = "Option::is_none")]
    hash: Option<String>,
    /// The contents it had before, the latest last.
    #[serde(rename = "o", default, skip_serializing_if = "Vec::is_empty")]
    old: Vec<String>,
    /// When, in days since 1970.
    #[serde(rename = "d", default)]
    day: u64,
}

/// A change of this device that is not in the cloud's record yet.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Own {
    hash: Option<String>,
    old: Vec<String>,
    /// The number of the record when it was made.
    at: u64,
}

/// A file as this device last saw it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Seen {
    path: String,
    hash: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    old: Vec<String>,
    /// The number of the record then.
    at: u64,
}

/// The record as it is in the cloud.
#[derive(Debug, Serialize, Deserialize)]
struct Log {
    version: u32,
    n: u64,
    files: BTreeMap<String, Record>,
}

/// The notes as the host keeps them.
#[derive(Debug, Default, Serialize, Deserialize)]
struct Kept {
    /// The key they were made with.
    key: String,
    n: u64,
    files: BTreeMap<String, Record>,
    /// By window: each has changes of its own to record.
    own: BTreeMap<String, BTreeMap<String, Own>>,
    seen: BTreeMap<String, Seen>,
}

/// What is wrong with a file in the cloud.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Wrong {
    /// It is not there, and no device says that it deleted it.
    Missing,
    /// It has a content it had before, and no device says that it went
    /// back to it.
    Old,
    /// A device deleted it, and it is there again as it was.
    Back,
}

#[derive(Debug, Clone)]
pub(crate) struct Suspect {
    pub path: String,
    pub wrong: Wrong,
    /// The content it has in the cloud.
    hash: Option<String>,
    since: u64,
}

/// A hash as it is noted; `None` when the service reports none.
fn short(hash: &str) -> Option<String> {
    if hash.is_empty() || hash.starts_with("etag:") {
        return None;
    }
    let digest = Sha256::digest(hash.as_bytes());
    Some(hex(&digest[..8]))
}

/// The folders around a path, the nearest first.
fn around(path: &str) -> impl Iterator<Item = &str> {
    path.rmatch_indices('/')
        .map(|(at, _)| &path[..at])
        .filter(|p| !p.is_empty())
}

fn is_in(path: &str, folder: &str) -> bool {
    path.strip_prefix(folder)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
}

/// A file of a synced folder. There can be very many, so that new ones are
/// not recorded.
fn in_synced_folder(path: &str) -> bool {
    path.starts_with("/folders/") && path.split('/').nth(4) == Some("files")
}

/// Session manifests change all the time and are only lists of documents.
fn is_noted(path: &str) -> bool {
    !is_in(path, "/sessions") && !path.is_empty()
}

/// Adds to the earlier contents of a file, of which `now` is not one.
fn add_old(old: &mut Vec<String>, more: impl IntoIterator<Item = String>, now: Option<&String>) {
    for hash in more {
        old.retain(|h| *h != hash);
        old.push(hash);
    }
    old.retain(|h| Some(h) != now);
    let extra = old.len().saturating_sub(MAX_OLD);
    old.drain(..extra);
}

#[derive(Debug, Default)]
pub(crate) struct Newest {
    /// The key of the encryption: without one nothing is noted.
    key: Option<String>,
    /// This window.
    writer: String,
    loaded: bool,
    /// The number of the record, the highest this device knows.
    n: u64,
    records: BTreeMap<String, Record>,
    own: BTreeMap<String, Own>,
    seen: BTreeMap<String, Seen>,
    suspects: BTreeMap<String, Suspect>,
    /// The user has this device's version sent, or the file deleted: these
    /// are not held.
    resending: BTreeSet<String>,
    /// The listing changed since the last [`check`](Self::check).
    pub look: bool,
    /// The revision of the record that was read (or written) last.
    pub log_rev: Option<String>,
    /// The paths in the last record written here, and its number.
    sent: (u64, Vec<String>),
    /// Since when the cloud has had an older record than it should.
    behind: Option<u64>,
    /// Other devices wait for what this one has to record.
    urgent: bool,
    written: u64,
    /// The notes are not as they were saved.
    dirty: bool,
    saved: u64,
    /// A newer version of NotepadEX wrote the record: hands off.
    pub off: bool,
    now: u64,
}

impl Newest {
    pub fn new(key: Option<&str>) -> Newest {
        Newest {
            key: key.map(str::to_owned),
            look: true,
            ..Newest::default()
        }
    }

    pub fn is_on(&self) -> bool {
        self.key.is_some() && !self.off
    }

    /// The cloud is listed from the start again.
    pub fn relist(&mut self) {
        self.log_rev = None;
        self.look = true;
    }

    // ----- between runs ------------------------------------------------------

    pub fn is_loaded(&self) -> bool {
        self.loaded
    }

    /// Takes what [`save`](Self::save) gave in an earlier run.
    pub fn load(&mut self, text: Option<&str>, writer: String) {
        self.loaded = true;
        self.writer = writer;
        let Some(kept) = self.parse(text) else { return };
        self.n = self.n.max(kept.n);
        for (k, record) in kept.files {
            self.records.entry(k).or_insert(record);
        }
        // (Another window may be recording the same: that does no harm.)
        for (k, own) in kept.own.into_values().flatten() {
            self.own.entry(k).or_insert(own);
        }
        for (k, seen) in kept.seen {
            self.seen.entry(k).or_insert(seen);
        }
    }

    fn parse(&self, text: Option<&str>) -> Option<Kept> {
        let kept: Kept = serde_json::from_str(text?).ok()?;
        (Some(&kept.key) == self.key.as_ref()).then_some(kept)
    }

    /// Whether it is time to save the notes.
    pub fn wants_save(&self, now: u64) -> bool {
        self.loaded
            && self.dirty
            && (self.seen.len() < MANY || self.urgent || now >= self.saved + LAZY_MS)
    }

    /// The notes for the next run, together with those that other windows
    /// of this device saved (`text`). A host without `folders` need not
    /// remember theirs.
    pub fn save(&mut self, text: Option<&str>, folders: bool, now: u64) -> String {
        self.dirty = false;
        self.saved = now;
        let mut kept = self.parse(text).unwrap_or_default();
        kept.key = self.key.clone().unwrap_or_default();
        kept.n = kept.n.max(self.n);
        for (k, record) in &self.records {
            if (folders || !is_in(k, "/folders"))
                && kept.files.get(k).is_none_or(|r| r.n < record.n)
            {
                kept.files.insert(k.clone(), record.clone());
            }
        }
        kept.own.remove(&self.writer);
        if !self.own.is_empty() {
            kept.own.insert(self.writer.clone(), self.own.clone());
        }
        for (k, seen) in &self.seen {
            let newer_there = kept
                .seen
                .get(k)
                .is_some_and(|s| s.at > seen.at || (s.at == seen.at && s.old.contains(&seen.hash)));
            if !newer_there {
                kept.seen.insert(k.clone(), seen.clone());
            }
        }
        // Deleted since.
        let gone: Vec<String> = kept
            .seen
            .iter()
            .filter(|(k, s)| {
                !self.seen.contains_key(*k)
                    && self
                        .record(k)
                        .is_some_and(|(n, r, _)| r.is_none() && n > s.at)
            })
            .map(|(k, _)| k.clone())
            .collect();
        for k in gone {
            kept.seen.remove(&k);
        }
        serde_json::to_string(&kept).unwrap_or_default()
    }

    // ----- what this device does ---------------------------------------------

    /// What was last done to a file, as recorded or done here: its number,
    /// the content, and the earlier ones.
    fn record(&self, k: &str) -> Option<(u64, Option<&String>, &Vec<String>)> {
        // (A folder deleted here took what was noted in it along: a note
        // about the file itself is younger.)
        if let Some(own) = std::iter::once(k)
            .chain(around(k))
            .enumerate()
            .filter_map(|(i, p)| self.own.get(p).filter(|o| i == 0 || o.hash.is_none()))
            .next()
        {
            return Some((u64::MAX, own.hash.as_ref(), &own.old));
        }
        self.shared(k).map(|r| (r.n, r.hash.as_ref(), &r.old))
    }

    fn shared(&self, k: &str) -> Option<&Record> {
        let mut best = self.records.get(k);
        for folder in around(k) {
            let deleted = self.records.get(folder).filter(|r| r.hash.is_none());
            if let Some(r) = deleted {
                if best.is_none_or(|b| b.n < r.n) {
                    best = Some(r);
                }
            }
        }
        best
    }

    /// This device wrote a file. `hash` as the service reports it.
    pub fn wrote(&mut self, path: &str, hash: &str) {
        let k = crypt::fold(path);
        if let (true, true, Some(hash)) = (self.is_on(), is_noted(&k), short(hash)) {
            self.note(k, path, hash);
        }
    }

    fn note(&mut self, k: String, path: &str, hash: String) {
        self.resending.remove(&k);
        self.suspects.remove(&k);
        let (mut old, mut deleted) = (Vec::new(), false);
        let record = self.record(&k);
        let known = record.is_some() || self.seen.contains_key(&k);
        let mut same = false;
        if let Some((_, now, before)) = record {
            deleted = now.is_none();
            same = now == Some(&hash);
            add_old(&mut old, before.iter().chain(now).cloned(), None);
        }
        if let Some(seen) = self.seen.get(&k) {
            same &= seen.hash == hash;
            let seen_before = seen.old.iter().chain([&seen.hash]).cloned();
            add_old(&mut old, seen_before, None);
        }
        if same {
            return;
        }
        let again = old.contains(&hash);
        add_old(&mut old, [], Some(&hash));
        if known || !in_synced_folder(&k) {
            self.urgent |= again || deleted;
            let own = Own {
                hash: Some(hash.clone()),
                old: old.clone(),
                at: self.n,
            };
            self.own.insert(k.clone(), own);
        }
        let seen = Seen {
            path: path.to_owned(),
            hash,
            old,
            at: self.n,
        };
        self.seen.insert(k, seen);
        self.dirty = true;
    }

    /// This device deleted a file, or a folder with everything in it.
    pub fn deleted(&mut self, path: &str) {
        let k = crypt::fold(path);
        if !self.is_on() || !is_noted(&k) {
            return;
        }
        let mut old = Vec::new();
        let records = self.records.iter().filter(|(p, _)| is_in(p, &k));
        for (_, r) in records {
            add_old(&mut old, r.old.iter().chain(&r.hash).cloned(), None);
        }
        for (_, o) in self.own.iter().filter(|(p, _)| is_in(p, &k)) {
            add_old(&mut old, o.old.iter().chain(&o.hash).cloned(), None);
        }
        for (_, s) in self.seen.iter().filter(|(p, _)| is_in(p, &k)) {
            add_old(&mut old, s.old.iter().chain([&s.hash]).cloned(), None);
        }
        self.own.retain(|p, _| !is_in(p, &k));
        self.seen.retain(|p, _| !is_in(p, &k));
        self.suspects.retain(|p, _| !is_in(p, &k));
        self.resending.retain(|p| !is_in(p, &k));
        let own = Own {
            hash: None,
            old,
            at: self.n,
        };
        self.own.insert(k, own);
        self.urgent = true;
        self.dirty = true;
    }

    // ----- what the cloud shows ----------------------------------------------

    /// What is wrong with a file that has this content in the cloud, or is
    /// not there.
    fn judge(&self, k: &str, listed: Option<&String>) -> Option<Wrong> {
        let seen = self.seen.get(k);
        let record = self.record(k);
        let newer = record.filter(|(n, _, _)| seen.is_none_or(|s| *n > s.at));
        let Some(hash) = listed else {
            return match (newer, seen) {
                (Some((_, None, _)), _) | (None, None) => None,
                _ => Some(Wrong::Missing),
            };
        };
        let in_record = record.is_some_and(|(_, _, old)| old.contains(hash));
        let was_seen = seen.is_some_and(|s| s.old.contains(hash));
        match (newer, seen) {
            (Some((_, Some(now), _)), _) if now == hash => None,
            (Some((_, Some(_), _)), _) => (in_record || was_seen).then_some(Wrong::Old),
            (Some((_, None, _)), seen) => {
                let last = seen.is_some_and(|s| s.hash == *hash);
                (in_record || was_seen || last).then_some(Wrong::Back)
            }
            (None, Some(seen)) if seen.hash == *hash => None,
            (None, Some(_)) => {
                let recorded = record.is_some_and(|(_, now, _)| now == Some(hash));
                (in_record || was_seen || recorded).then_some(Wrong::Old)
            }
            (None, None) => None,
        }
    }

    /// Whether a content that was just downloaded is an old one.
    /// `hash` is that of the bytes, whatever the service says.
    pub fn is_old(&self, path: &str, hash: &str) -> bool {
        let k = crypt::fold(path);
        self.is_on()
            && is_noted(&k)
            && !self.suspects.contains_key(&k)
            && !self.resending.contains(&k)
            && short(hash).is_some_and(|h| self.judge(&k, Some(&h)).is_some())
    }

    /// Compares a listing (folded path, path and hash) with what is known.
    /// `relevant` tells for a folded path whether this window has to do
    /// with it.
    pub fn check<'a, F: FnOnce() -> String>(
        &mut self,
        listing: impl Iterator<Item = (&'a str, F, &'a str)>,
        relevant: impl Fn(&str) -> bool,
        now: u64,
    ) {
        self.look = false;
        self.now = now;
        let before = std::mem::take(&mut self.suspects);
        let since = |k: &str| before.get(k).map_or(now, |s| s.since);
        let mut suspects = BTreeMap::new();
        let mut there = BTreeSet::new();
        let mut current: BTreeMap<String, String> = BTreeMap::new();
        for (k, path, hash) in listing {
            if !is_noted(k) {
                continue;
            }
            there.insert(k);
            let Some(hash) = short(hash) else { continue };
            if self.own.contains_key(k) {
                current.insert(k.to_owned(), hash.clone());
            }
            if !relevant(k) {
                continue;
            }
            if let Some(wrong) = self.judge(k, Some(&hash)) {
                let suspect = Suspect {
                    path: path(),
                    wrong,
                    hash: Some(hash),
                    since: since(k),
                };
                suspects.insert(k.to_owned(), suspect);
                continue;
            }
            match self.seen.get_mut(k) {
                Some(seen) => {
                    if seen.hash == hash && seen.at == self.n {
                        continue;
                    }
                    let last = std::mem::replace(&mut seen.hash, hash);
                    let hash = seen.hash.clone();
                    add_old(&mut seen.old, [last], Some(&hash));
                    self.dirty |= seen.at != self.n || !seen.old.is_empty();
                    seen.at = self.n;
                }
                None => {
                    let seen = Seen {
                        path: path(),
                        hash,
                        old: Vec::new(),
                        at: self.n,
                    };
                    self.seen.insert(k.to_owned(), seen);
                    self.dirty = true;
                }
            }
        }
        let recorded = self.records.iter().filter(|(_, r)| r.hash.is_some());
        let absent: BTreeSet<String> = recorded
            .map(|(k, _)| k)
            .chain(self.seen.keys())
            .filter(|k| !there.contains(k.as_str()) && relevant(k))
            .cloned()
            .collect();
        for k in absent {
            let Some(wrong) = self.judge(&k, None) else {
                self.dirty |= self.seen.remove(&k).is_some();
                continue;
            };
            let suspect = Suspect {
                path: self.seen.get(&k).map_or(k.clone(), |s| s.path.clone()),
                wrong,
                hash: None,
                since: since(&k),
            };
            suspects.insert(k, suspect);
        }
        self.resending.retain(|k| suspects.contains_key(k));
        self.suspects = suspects;

        // Another device was faster, or changed the file since: what this
        // one had to say about it is out of date.
        let outdated: Vec<String> = self
            .own
            .iter()
            .filter(|(k, own)| {
                let listed = current.get(*k);
                let theirs = self.shared(k).filter(|r| r.n > own.at);
                let is_there = there.contains(k.as_str());
                let as_theirs = theirs.is_some_and(|r| match &r.hash {
                    Some(hash) => listed == Some(hash),
                    None => !is_there,
                });
                let newer = own.hash.is_some()
                    && listed.is_some_and(|h| own.hash.as_ref() != Some(h) && !own.old.contains(h));
                as_theirs || newer
            })
            .map(|(k, _)| k.clone())
            .collect();
        for k in outdated {
            self.own.remove(&k);
            self.dirty = true;
        }
        self.urgent &= !self.own.is_empty();
    }

    // ----- what is held ------------------------------------------------------

    /// Whether the engine has to leave this file alone.
    pub fn holds(&self, path: &str) -> bool {
        if self.suspects.is_empty() {
            return false;
        }
        let k = crypt::fold(path);
        self.suspects.contains_key(&k) && !self.resending.contains(&k)
    }

    /// The same for a folder of the cloud: something in it is held, but for
    /// what is in `except`.
    pub fn holds_in(&self, folder: &str, except: &str) -> bool {
        let inside = format!("{}/", crypt::fold(folder));
        self.suspects
            .range(inside.clone()..)
            .take_while(|(k, _)| k.starts_with(&inside))
            .any(|(k, _)| !k.starts_with(except) && !self.resending.contains(k))
    }

    /// The files the user has to decide about, by folded path.
    pub fn reported(&self) -> impl Iterator<Item = (&String, &Suspect)> {
        self.suspects
            .iter()
            .filter(|(k, s)| self.now >= s.since + GRACE_MS && !self.resending.contains(*k))
    }

    /// Whether the cloud keeps giving out an old record, or none.
    pub fn is_behind(&self) -> bool {
        self.behind.is_some_and(|b| self.now >= b + GRACE_MS)
    }

    /// The user says that the cloud is right about a file.
    pub fn accept(&mut self, k: &str) {
        let Some(suspect) = self.suspects.remove(k) else {
            return;
        };
        match suspect.hash {
            Some(hash) => self.note(k.to_owned(), &suspect.path, hash),
            None => self.deleted(k),
        }
        self.urgent = true;
        self.look = true;
    }

    /// This device's version of a file is about to be sent.
    pub fn resend(&mut self, k: &str) {
        self.resending.insert(k.to_owned());
    }

    // ----- the record in the cloud -------------------------------------------

    /// Takes in the record that is in the cloud now; `None` when there is
    /// none, or it cannot be opened.
    pub fn read(&mut self, bytes: Option<&[u8]>, now: u64) {
        #[derive(Deserialize)]
        struct Version {
            version: u32,
        }
        let newer = |b: &[u8]| serde_json::from_slice::<Version>(b).is_ok_and(|v| v.version > 1);
        if bytes.is_some_and(newer) {
            self.off = true;
            self.suspects.clear();
            return;
        }
        let log = bytes.and_then(|b| serde_json::from_slice::<Log>(b).ok());
        let n = log.as_ref().map_or(0, |l| l.n);
        if n < self.n {
            self.behind.get_or_insert(now);
        } else {
            self.behind = None;
        }
        let files = log.map(|l| l.files).unwrap_or_default();
        // Google Drive cannot write "only if nobody else did": what this
        // device recorded last may have been overwritten.
        let (sent, paths) = std::mem::take(&mut self.sent);
        for k in paths.into_iter().filter(|_| n >= sent) {
            let lost = files.get(&k).is_none_or(|r| r.n < sent)
                && !around(&k).any(|f| files.get(f).is_some_and(|r| r.n >= sent));
            let mine = self.records.get(&k).filter(|r| lost && r.n == sent);
            if let Some(r) = mine {
                let own = Own {
                    hash: r.hash.clone(),
                    old: r.old.clone(),
                    at: sent,
                };
                self.own.entry(k).or_insert(own);
                self.urgent = true;
            }
        }
        for (k, record) in files {
            if self.records.get(&k).is_none_or(|r| r.n < record.n) {
                self.records.insert(k, record);
                self.look = true;
                self.dirty = true;
            }
        }
        self.dirty |= n > self.n;
        self.n = self.n.max(n);
    }

    /// Whether it is time to write the record.
    pub fn wants_write(&self, now: u64) -> bool {
        let waited = now >= self.written + LAZY_MS;
        self.is_on() && (self.urgent || (waited && (!self.own.is_empty() || self.behind.is_some())))
    }

    /// The record with this device's changes, to be written over the one
    /// that was read last.
    pub fn compose(&self, now: u64) -> (Composed, Vec<u8>) {
        let (n, day) = (self.n + 1, now / DAY_MS);
        let mut files = self.records.clone();
        for (k, own) in &self.own {
            let mut old = own.old.clone();
            if let Some(theirs) = files.get(k).filter(|r| r.n > own.at) {
                let theirs = theirs.old.iter().chain(&theirs.hash).cloned();
                add_old(&mut old, theirs, own.hash.as_ref());
            }
            if own.hash.is_none() {
                files.retain(|p, _| !is_in(p, k));
            }
            let record = Record {
                n,
                hash: own.hash.clone(),
                old,
                day,
            };
            files.insert(k.clone(), record);
        }
        files.retain(|_, r| r.hash.is_some() || r.day + KEEP_DAYS >= day);
        if files.len() > MAX_RECORDS {
            let mut numbers: Vec<u64> = files.values().map(|r| r.n).collect();
            numbers.sort_unstable();
            let from = numbers[files.len() - MAX_RECORDS];
            files.retain(|_, r| r.n >= from);
        }
        let log = Log {
            version: 1,
            n,
            files,
        };
        let bytes = serde_json::to_vec(&log).unwrap_or_default();
        let composed = Composed {
            n,
            files: log.files,
        };
        (composed, bytes)
    }

    /// The record was written.
    pub fn recorded(&mut self, log: Composed, rev: String, now: u64) {
        self.n = log.n;
        self.records = log.files;
        let own = std::mem::take(&mut self.own);
        self.sent = (log.n, own.into_keys().collect());
        self.log_rev = Some(rev);
        self.tried(now);
        self.urgent = false;
        self.look = true;
        self.dirty = true;
    }

    /// Writing it was tried.
    pub fn tried(&mut self, now: u64) {
        self.written = now;
    }
}

/// A record on its way to the cloud.
pub(crate) struct Composed {
    n: u64,
    files: BTreeMap<String, Record>,
}

#[cfg(test)]
mod tests {
    use super::*;

    const DOC: &str = "/00ff/Plan.txt";

    fn device() -> Newest {
        let mut newest = Newest::new(Some("key"));
        newest.load(None, "w".into());
        newest
    }

    fn list(newest: &mut Newest, files: &[(&str, &str)], now: u64) {
        let folded: Vec<String> = files.iter().map(|(p, _)| crypt::fold(p)).collect();
        let listing = folded
            .iter()
            .zip(files)
            .map(|(k, (p, h))| (k.as_str(), || (*p).to_owned(), *h));
        newest.check(listing, |_| true, now);
    }

    fn write(from: &mut Newest, now: u64) -> Vec<u8> {
        let (log, bytes) = from.compose(now);
        from.recorded(log, "r".into(), now);
        bytes
    }

    fn wrong(newest: &Newest) -> Vec<Wrong> {
        newest.suspects.values().map(|s| s.wrong).collect()
    }

    #[test]
    fn a_change_is_new_and_an_old_content_is_not() {
        let mut b = device();
        for (i, hash) in ["1", "2", "3"].into_iter().enumerate() {
            list(&mut b, &[(DOC, hash)], i as u64);
            assert!(wrong(&b).is_empty());
        }
        list(&mut b, &[(DOC, "1")], 10);
        assert_eq!(wrong(&b), [Wrong::Old]);
        assert!(
            b.holds(DOC) && b.holds_in("/00ff", "/00ff/.embedded/") && !b.is_old("/00ff/x", "1")
        );
        assert_eq!(b.reported().count(), 0);
        list(&mut b, &[(DOC, "1")], 10 + GRACE_MS);
        assert_eq!(b.reported().count(), 1);
        // The newest one again: all is well.
        list(&mut b, &[(DOC, "3")], 11 + GRACE_MS);
        assert!(wrong(&b).is_empty());
    }

    #[test]
    fn the_record_explains_deletions_and_undo() {
        let (mut a, mut b) = (device(), device());
        a.wrote(DOC, "1");
        a.wrote(DOC, "2");
        list(&mut b, &[(DOC, "1")], 0);
        list(&mut b, &[(DOC, "2")], 0);
        assert!(!a.wants_write(1));
        a.wrote(DOC, "1");
        assert!(a.wants_write(1), "going back is urgent");
        list(&mut b, &[(DOC, "1")], 1);
        assert_eq!(wrong(&b), [Wrong::Old]);
        b.read(Some(&write(&mut a, 1)), 1);
        list(&mut b, &[(DOC, "1")], 1);
        assert!(wrong(&b).is_empty());

        a.deleted("/00ff");
        list(&mut b, &[], 2);
        assert_eq!(wrong(&b), [Wrong::Missing]);
        b.read(Some(&write(&mut a, 2)), 2);
        list(&mut b, &[], 2);
        assert!(wrong(&b).is_empty());
        // And it does not come back, not even to a device that never saw
        // it. With a new content it does.
        let mut c = device();
        c.read(Some(&a.compose(3).1), 3);
        for d in [&mut b, &mut c] {
            list(d, &[(DOC, "1")], 3);
            assert_eq!(wrong(d), [Wrong::Back]);
            list(d, &[(DOC, "9")], 3);
            assert!(wrong(d).is_empty());
        }
    }

    #[test]
    fn an_old_record_is_noticed_and_replaced() {
        let (mut a, mut b) = (device(), device());
        a.wrote(DOC, "1");
        let first = write(&mut a, 0);
        a.wrote(DOC, "2");
        b.read(Some(&write(&mut a, 1)), 1);
        list(&mut b, &[(DOC, "2")], 1);
        // Both go back together: the notes here know better.
        b.read(Some(&first), 2);
        list(&mut b, &[(DOC, "1")], 2);
        assert_eq!(wrong(&b), [Wrong::Old]);
        assert!(b.wants_write(2 + LAZY_MS));
        list(&mut b, &[(DOC, "1")], 2 + GRACE_MS);
        assert!(b.is_behind());
        let healed = write(&mut b, 3);
        b.read(Some(&healed), 4);
        assert!(!b.is_behind());
        let mut c = device();
        c.read(Some(&healed), 4);
        list(&mut c, &[(DOC, "1")], 4);
        assert_eq!(wrong(&c), [Wrong::Old]);
    }

    #[test]
    fn a_change_wins_over_a_deletion_made_at_the_same_time() {
        let (mut a, mut b, mut c) = (device(), device(), device());
        for d in [&mut a, &mut b, &mut c] {
            list(d, &[(DOC, "1")], 0);
        }
        a.deleted("/00ff");
        b.wrote(DOC, "2");
        a.read(Some(&write(&mut b, 1)), 1);
        list(&mut a, &[(DOC, "2")], 1);
        assert!(wrong(&a).is_empty());
        c.read(Some(&write(&mut a, 2)), 2);
        list(&mut c, &[(DOC, "2")], 2);
        assert!(wrong(&c).is_empty());
    }

    #[test]
    fn what_the_user_accepts_holds_everywhere() {
        let (mut a, mut b) = (device(), device());
        let files = [(DOC, "1"), ("/00aa/b", "1")];
        for d in [&mut a, &mut b] {
            list(d, &files, 0);
            list(d, &[(DOC, "2"), files[1]], 1);
            list(d, &[(DOC, "1")], 2);
            assert_eq!(wrong(d), [Wrong::Missing, Wrong::Old]);
        }
        for k in ["/00ff/plan.txt", "/00aa/b"] {
            a.accept(k);
        }
        list(&mut a, &[(DOC, "1")], 3);
        assert!(wrong(&a).is_empty());
        b.read(Some(&write(&mut a, 3)), 3);
        list(&mut b, &[(DOC, "1")], 3);
        assert!(wrong(&b).is_empty());
    }

    #[test]
    fn notes_survive_a_restart_and_other_windows() {
        let mut a = device();
        list(&mut a, &[(DOC, "1"), ("/00aa/b", "1")], 0);
        list(&mut a, &[(DOC, "2"), ("/00aa/b", "1")], 0);
        a.deleted("/00aa");
        let text = a.save(None, true, 0);
        let mut w = Newest::new(Some("key"));
        w.load(Some(&text), "other".into());
        list(&mut w, &[(DOC, "1")], 1);
        assert_eq!(wrong(&w), [Wrong::Old]);
        let text = w.save(Some(&text), true, 1);
        assert_eq!(w.parse(Some(&text)).unwrap().own.len(), 2);
        // Notes of another key say nothing.
        let mut other = Newest::new(Some("key 2"));
        other.load(Some(&text), "w".into());
        assert!(other.seen.is_empty() && other.own.is_empty());
    }

    #[test]
    fn files_of_folders_are_recorded_once_they_change() {
        let mut a = device();
        let path = "/folders/v1/00ff/files/a.txt";
        a.wrote(path, "1");
        assert!(a.own.is_empty() && a.seen.len() == 1);
        a.wrote(path, "2");
        assert_eq!(a.own.len(), 1);
        a.wrote("/sessions/00ff/session.json", "1");
        assert_eq!(a.own.len(), 1);
    }
}
