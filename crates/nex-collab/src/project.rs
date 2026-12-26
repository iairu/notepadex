//! The folder that is shared, on the computer of the person who shares:
//! which of its files the others see, the search in them, and the files and
//! folders they make, rename and delete.
//!
//! What the others name is only ever looked up in the list made here. So
//! hidden files, those that `.gitignore` names and those that hold keys
//! can be neither seen nor opened nor searched, and nothing outside of the
//! folder can be reached: not with `..`, and not through a link.
//!
//! The rules are here. The desktop app has threads for the disk
//! ([`disk`]), and the web app what the browser tells of a folder that the
//! user opened (`page`).

#[cfg(not(target_arch = "wasm32"))]
mod disk;
#[cfg(any(test, target_arch = "wasm32"))]
#[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]
mod page;

#[cfg(not(target_arch = "wasm32"))]
pub use disk::{Files, Folder};
#[cfg(target_arch = "wasm32")]
pub use page::{Files, Folder};

use crate::wire::{Found, Query, MAX_FILES};
use nex_core::Document;
use std::collections::BTreeSet;
use std::path::Path;
use std::time::Duration;
use web_time::Instant;

/// Folders with the code of other people, which often no `.gitignore`
/// names.
const SKIPPED: &[&str] = &[
    "node_modules",
    "bower_components",
    "site-packages",
    "__pycache__",
];
/// Files that hold keys, by extension and by name.
const KEY_EXTS: &[&str] = &[
    "pem", "key", "p12", "pfx", "p8", "kdbx", "keystore", "jks", "ppk", "asc", "gpg", "age", "env",
    "tfstate", "tfvars", "ovpn",
];
const KEY_NAMES: &[&str] = &[
    "id_rsa",
    "id_dsa",
    "id_ecdsa",
    "id_ed25519",
    "credentials",
    "credentials.json",
    "secrets.json",
    "secrets.toml",
    "secrets.yaml",
    "secrets.yml",
];
/// Files that systems and git put into folders: a folder with nothing else
/// is empty.
const NOTHING: &[&str] = &[".DS_Store", ".gitkeep", "Thumbs.db", "desktop.ini"];
/// The longest path of a file somebody makes.
const MAX_PATH: usize = 1024;
/// A search ends after this many lines.
pub const MAX_FOUND: usize = 1000;
/// The bytes shown of a long line.
const EXCERPT: usize = 200;

const GONE: &str = "This is not in the shared folder.";
const OVER: &str = "No folder is shared any more.";
const NOT_ALL: &str = "There are files in this folder that are not shared, so only the person who \
                       shares can do this.";
const UNREADABLE: &str = "The file cannot be read.";
const TOO_LARGE: &str = "The file is too large to share.";

/// Whether a file with this name may hold a key or a password.
fn holds_keys(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    let ext = name.rsplit_once('.').map_or("", |(_, e)| e);
    KEY_EXTS.contains(&ext) || KEY_NAMES.contains(&name.as_str())
}

/// Whether others may give this name to a file or folder: it has to be one
/// that they see then, and that every system can have.
fn nameable(name: &str) -> Result<(), String> {
    let stem = name.split('.').next().unwrap_or(name).to_ascii_uppercase();
    let device = matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || (stem.len() == 4
            && (stem.starts_with("COM") || stem.starts_with("LPT"))
            && stem.ends_with(|c: char| c.is_ascii_digit()));
    if name.is_empty() {
        return Err("Type a name.".into());
    }
    if name.starts_with('.') {
        return Err("Names that start with a dot are hidden, and not shared.".into());
    }
    if holds_keys(name) || SKIPPED.contains(&name) {
        return Err(format!("\"{name}\" is a name that is not shared."));
    }
    let odd = |c: char| c.is_control() || "<>:\"/\\|?*".contains(c);
    if name.contains(odd) || name.ends_with(['.', ' ']) || name.starts_with(' ') || device {
        return Err(format!("\"{name}\" cannot be the name of a file."));
    }
    Ok(())
}

/// The same for each part of a path in the folder.
fn nameable_path(rel: &str) -> Result<(), String> {
    if rel.len() > MAX_PATH {
        return Err("The name is too long.".into());
    }
    rel.split('/').try_for_each(nameable)
}

/// What the others see of the folder.
#[derive(Debug, Default, PartialEq, Eq)]
struct Listing {
    /// Sorted.
    files: Vec<String>,
    /// All folders in it that were looked into.
    dirs: BTreeSet<String>,
    /// There are more files than fit.
    cut: bool,
}

impl Listing {
    fn has(&self, rel: &str) -> bool {
        self.files.binary_search_by(|f| f.as_str().cmp(rel)).is_ok()
    }

    /// The folders without any file. One whose files are not shown is left
    /// out: its name is not shown either.
    fn empty(&self, root: &Path, bare: impl Fn(&Path) -> bool) -> Vec<String> {
        let mut full = BTreeSet::new();
        for f in &self.files {
            let mut dir = f.as_str();
            while let Some((up, _)) = dir.rsplit_once('/') {
                if !full.insert(up) {
                    break;
                }
                dir = up;
            }
        }
        self.dirs
            .iter()
            .filter(|d| !full.contains(d.as_str()) && bare(&root.join(d)))
            .take(MAX_FILES)
            .cloned()
            .collect()
    }
}

/// A path from the folder on, as the others have it.
fn shown(rel: &Path) -> Option<String> {
    // (a name that is not text could not be asked for)
    let rel = rel.to_str().filter(|r| !r.chars().any(char::is_control))?;
    Some(if cfg!(windows) {
        rel.replace('\\', "/")
    } else {
        rel.to_string()
    })
}

/// The text of a file that can be shared, and why it cannot be.
fn text_of(bytes: Vec<u8>) -> Result<Vec<u8>, &'static str> {
    let utf16 = bytes.starts_with(&[0xFF, 0xFE]) || bytes.starts_with(&[0xFE, 0xFF]);
    if !utf16 && bytes.iter().take(8192).any(|b| *b == 0) {
        return Err("Only text can be shared.");
    }
    if nex_core::age::is_encrypted(&bytes) {
        return Err("A password-protected document is not shared.");
    }
    Ok(bytes)
}

fn pattern(q: &Query) -> Result<regex::Regex, String> {
    if q.text.is_empty() || q.text.len() > 1000 {
        return Err("There is nothing to look for.".into());
    }
    let mut p = if q.regex {
        format!("(?:{})", q.text)
    } else {
        regex::escape(&q.text)
    };
    if q.word {
        // "-x" as a word begins anywhere
        let word = |c: Option<char>| q.regex || c.is_some_and(|c| c.is_alphanumeric() || c == '_');
        let left = if word(q.text.chars().next()) {
            r"\b"
        } else {
            ""
        };
        let right = if word(q.text.chars().last()) {
            r"\b"
        } else {
            ""
        };
        p = format!("{left}{p}{right}");
    }
    regex::RegexBuilder::new(&p)
        .case_insensitive(!q.case)
        .size_limit(4 << 20)
        .build()
        .map_err(|_| "This is not a regular expression that can be searched for.".into())
}

/// The lines found, until they are told.
struct Hits {
    some: Vec<Found>,
    total: usize,
    told: Instant,
}

impl Hits {
    fn new() -> Hits {
        Hits {
            some: Vec::new(),
            total: 0,
            told: Instant::now(),
        }
    }

    /// Looks for lines that match in the text of `rel`. False when there
    /// are too many.
    fn look(&mut self, re: &regex::Regex, rel: &str, text: &str) -> bool {
        // (nor can a secret be guessed by what is found)
        let text = nex_core::leaks::mask(text);
        for (n, line) in text.lines().enumerate() {
            let Some(m) = re.find(line) else {
                continue;
            };
            if self.total == MAX_FOUND {
                return false;
            }
            self.total += 1;
            let (text, hit) = excerpt(line, m.start(), m.end());
            self.some.push(Found {
                path: rel.to_string(),
                line: n as u32,
                text,
                hit,
            });
        }
        true
    }

    /// What is to be told now: a few at a time, and with `last` all.
    fn take(&mut self, last: bool) -> Option<Vec<Found>> {
        let due = last || self.told.elapsed() > Duration::from_millis(150);
        if self.some.is_empty() || !due {
            return None;
        }
        self.told = Instant::now();
        Some(std::mem::take(&mut self.some))
    }
}

/// The text of a file, whatever it is encoded in.
fn decoded(bytes: Vec<u8>) -> String {
    String::from_utf8(bytes).unwrap_or_else(|e| Document::from_bytes(e.as_bytes()).text())
}

/// The part of `line` around the bytes `a..b`, without its indent, and
/// where those are in it.
fn excerpt(line: &str, a: usize, b: usize) -> (String, (u32, u32)) {
    let mut from = (line.len() - line.trim_start().len()).min(a);
    if a - from > EXCERPT / 2 {
        from = a - EXCERPT / 4;
    }
    while !line.is_char_boundary(from) {
        from -= 1;
    }
    let mut to = line.len().min(from + EXCERPT);
    while !line.is_char_boundary(to) {
        to -= 1;
    }
    let text = line[from..to].to_string();
    let end = b.min(to) - from;
    (text, ((a - from) as u32, end as u32))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_lines_are_cut_around_the_hit() {
        let line = format!("{}needle{}", "ž".repeat(500), "ü".repeat(500));
        let (text, (a, b)) = excerpt(&line, 1000, 1006);
        assert_eq!(&text[a as usize..b as usize], "needle");
        assert!(text.len() <= EXCERPT);
        // a hit longer than what is shown
        let (text, (a, b)) = excerpt(&line, 0, 2000);
        assert!(text.get(a as usize..b as usize).is_some());
    }
}
