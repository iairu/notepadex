//! Which keys an update may be signed with, and which versions were
//! withdrawn. Both are small signed texts beside the releases on GitHub, in
//! the pre-release [`BESIDE`], so that installed copies learn of a change
//! without a new version (docs/RELEASING.md, "Signing updates").
//!
//! **The keys**: keys.txt has the first ones. Each step of the chain
//! ([`CHAIN`]) names all the keys that count from then on, and is signed with
//! one that counted before it, or with the recovery key (recovery.txt). A
//! chain with more steps of the recovery key wins over any other, so whoever
//! stole a key and made steps of their own with it loses again.
//!
//! **The withdrawn versions** ([`LIST`]) are never installed. The list ends on
//! a day: somebody who controls GitHub, but has no key, can hide a newer list
//! only until then. A copy that has seen a list once goes on with updates by
//! itself only while it has one that is not over.
//!
//! Such a text is the four lines of a minisign signature and then what was
//! signed; the chain has one such block after the other.

use super::signature::{self, signed_by};
use super::stages::seconds;
use sha2::Digest as _;

/// Where both files are.
pub const BESIDE: &str = "https://github.com/iairu/notepadex/releases/download/update-trust/";
pub const CHAIN: &str = "key-chain.txt";
pub const LIST: &str = "withdrawn-versions.txt";
/// Neither gets nearly as long.
pub const LONGEST: u64 = 256 << 10;

/// The first lines of what is signed: one text cannot pass for another.
const STEP: &str = "NotepadEX update keys";
const WITHDRAWN: &str = "NotepadEX withdrawn versions";

/// A signature and what it signs.
struct Block<'a> {
    /// Where it starts in the text.
    at: usize,
    signature: &'a str,
    body: &'a str,
}

fn blocks(text: &str) -> Result<Vec<Block<'_>>, String> {
    let mut lines = Vec::new();
    let mut at = 0;
    for line in text.split_inclusive('\n') {
        lines.push((at, line));
        at += line.len();
    }
    let starts: Vec<usize> = (0..lines.len())
        .filter(|&n| lines[n].1.starts_with("untrusted comment:"))
        .collect();
    if starts.first().is_some_and(|&n| n != 0) || (starts.is_empty() && !text.is_empty()) {
        return Err("it does not begin with a signature".into());
    }
    let place = |n: usize| lines.get(n).map_or(text.len(), |l| l.0);
    Ok(starts
        .iter()
        .enumerate()
        .map(|(i, &n)| {
            let end = starts.get(i + 1).map_or(text.len(), |&n| place(n));
            let body = place(n + 4).min(end);
            Block {
                at: place(n),
                signature: &text[place(n)..body],
                body: &text[body..end],
            }
        })
        .collect())
}

/// The keys that count.
#[derive(Clone, Debug, PartialEq)]
pub struct Keys {
    pub keys: Vec<String>,
    recovery: Vec<String>,
    /// How many steps were signed with the recovery key.
    recoveries: usize,
    /// The chain that led here.
    pub chain: String,
}

impl Keys {
    pub fn first(keys: Vec<String>, recovery: Vec<String>) -> Keys {
        Keys {
            keys,
            recovery,
            recoveries: 0,
            chain: String::new(),
        }
    }

    /// Those of keys.txt and recovery.txt, from which every chain starts.
    pub fn first_ones() -> Keys {
        Self::first(
            signature::lines(include_str!("keys.txt")),
            signature::lines(include_str!("recovery.txt")),
        )
    }

    /// Those that this program was built with.
    pub fn built_in() -> Keys {
        let first = Self::first_ones();
        let chain = include_str!("key-chain.txt");
        first.follow(chain).unwrap_or(first)
    }

    /// The keys after all steps of `chain`, which starts from these.
    pub fn follow(&self, chain: &str) -> Result<Keys, String> {
        let mut now = self.clone();
        for b in blocks(chain)? {
            let mut lines = b.body.lines();
            let before = super::desktop::hex(&sha2::Sha256::digest(&chain[..b.at]));
            if lines.next() != Some(STEP) || lines.next() != Some(&format!("after {before}")) {
                return Err("a step is not in its place".into());
            }
            let recovers = signed_by(&now.recovery, b.body, b.signature).is_ok();
            if !recovers {
                signed_by(&now.keys, b.body, b.signature)?;
            }
            let keys = b.body.lines().filter_map(|l| l.strip_prefix("key "));
            let keys: Vec<String> = keys.map(str::to_string).collect();
            if keys.is_empty() || !keys.iter().all(|k| signature::is_key(k)) {
                return Err("a step has no good key".into());
            }
            if recovers {
                now.recoveries += 1;
            }
            now.keys = keys;
        }
        now.chain = chain.to_string();
        Ok(now)
    }

    /// Takes over `chain`, a newer one for those who started from `first`.
    /// An older one, or another one of a key that was stolen, is left alone.
    pub fn take(&mut self, first: &Keys, chain: &str) {
        if let Ok(new) = first.follow(chain) {
            if new.recoveries > self.recoveries
                || (new.recoveries == self.recoveries && chain.starts_with(&self.chain))
            {
                *self = new;
            }
        }
    }

    pub fn recovered_since(&self, before: &Keys) -> bool {
        self.recoveries > before.recoveries
    }

    /// The withdrawn versions in `text`, when it was signed with a key that
    /// counts or with the recovery key.
    pub fn list(&self, text: &str) -> Result<List, String> {
        let blocks = blocks(text)?;
        let [b] = &blocks[..] else {
            return Err("it is not one list".into());
        };
        let keys = [&self.keys[..], &self.recovery[..]].concat();
        signed_by(&keys, b.body, b.signature)?;
        if b.body.lines().next() != Some(WITHDRAWN) {
            return Err("its signature is for another text".into());
        }
        let time = |what: &str| {
            let mut lines = b.body.lines();
            let time = lines.find_map(|l| l.strip_prefix(what)).and_then(seconds);
            time.ok_or(format!("it has no time after \"{what}\""))
        };
        let versions = b.body.lines().filter_map(|l| l.strip_prefix("withdrawn "));
        Ok(List {
            issued: time("issued ")?,
            expires: time("expires ")?,
            versions: versions
                .map(|l| {
                    let (version, why) = l.split_once(' ').unwrap_or((l, ""));
                    (version.to_string(), why.trim().to_string())
                })
                .collect(),
            text: text.to_string(),
        })
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct List {
    issued: i64,
    expires: i64,
    /// Each with the reason, for the user.
    versions: Vec<(String, String)>,
    pub text: String,
}

/// What is known about both now.
#[derive(Clone, Debug)]
pub struct Trust {
    pub keys: Keys,
    pub list: Option<List>,
    /// There was a list at some time.
    seen: bool,
}

impl Trust {
    /// From what was remembered, and from what GitHub has now, when it could
    /// be asked. The newer of the two counts, each only with a good signature.
    pub fn new(
        first: &Keys,
        built_in: &Keys,
        remembered: (Option<&str>, Option<&str>),
        found: (Option<&str>, Option<&str>),
    ) -> Trust {
        let mut keys = built_in.clone();
        for chain in [remembered.0, found.0].into_iter().flatten() {
            keys.take(first, chain);
        }
        let lists = [remembered.1, found.1].into_iter().flatten();
        let list = lists
            .filter_map(|text| keys.list(text).ok())
            .max_by_key(|l| l.issued);
        Trust {
            seen: remembered.1.is_some() || list.is_some(),
            keys,
            list,
        }
    }

    /// Why `version` was withdrawn, if it was. This also counts when the list
    /// is over.
    pub fn withdrawn(&self, version: &str) -> Option<String> {
        let mut versions = self.list.iter().flat_map(|l| &l.versions);
        let (_, why) = versions.find(|(v, _)| v == version)?;
        Some(match why.as_str() {
            "" => format!("v{version} was withdrawn"),
            why => format!("v{version} was withdrawn: {why}"),
        })
    }

    /// A newer list may exist and be kept from this computer.
    pub fn is_over(&self, now: i64) -> bool {
        self.seen && self.list.as_ref().is_none_or(|l| now >= l.expires)
    }
}

#[cfg(test)]
#[path = "trust_tests.rs"]
mod tests;
