//! What is known of the copies of files of servers, kept next to them for
//! the next start:
//!
//! * the file as it was on the server when it was read or written last, so
//!   that a change made there since is asked about before a save replaces
//!   it, also when NotepadEX was closed in between;
//! * the copies that were saved and have not got to the server yet. When
//!   NotepadEX ends before that, killed or closed, the next start sends them.
//!
//! A NotepadEX whose window is gone may still send. It holds a mark
//! meanwhile (crate::leaving), and no other one sends the same files.

use super::Stamp;
use crate::leaving::{self, Mark};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

const FILE: &str = "copies.json";
/// The kind of the mark, and the folder it is in.
const SENDING: &str = "sending";

#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Copy {
    stamp: Option<Stamp>,
    unsent: bool,
}

pub struct Kept {
    file: PathBuf,
    copies: BTreeMap<PathBuf, Copy>,
    /// How many times each copy is on its way.
    sending: BTreeMap<PathBuf, usize>,
    /// Held while there are any.
    mark: Option<Mark>,
    /// Copies that were on their way when it went wrong.
    cut: BTreeSet<PathBuf>,
    /// Copies on their way that an earlier start did not get there.
    again: BTreeSet<PathBuf>,
    /// Copies that are being written, and whether they were unsent before.
    /// The file says that they are, before they change: NotepadEX can end
    /// between the write and the first word to the server.
    written: BTreeMap<PathBuf, bool>,
}

impl Default for Kept {
    fn default() -> Self {
        Kept::of(&super::cache_root())
    }
}

fn read(file: &Path) -> BTreeMap<PathBuf, Copy> {
    let text = std::fs::read_to_string(file).unwrap_or_default();
    let all: Value = serde_json::from_str(&text).unwrap_or_default();
    let dir = file.parent().unwrap_or(Path::new(""));
    let copies = all["copies"].as_object().into_iter().flatten();
    copies
        .map(|(name, v)| {
            let size = v["size"].as_u64();
            let mtime = v["mtime"].as_u64().and_then(|t| t.try_into().ok());
            let copy = Copy {
                stamp: size.zip(mtime).map(|(size, mtime)| Stamp { size, mtime }),
                unsent: v["unsent"] == true,
            };
            (dir.join(name), copy)
        })
        .collect()
}

impl Kept {
    fn of(dir: &Path) -> Kept {
        let file = dir.join(FILE);
        let mut copies = read(&file);
        copies.retain(|path, _| path.is_file());
        Kept {
            file,
            copies,
            sending: BTreeMap::new(),
            mark: None,
            cut: BTreeSet::new(),
            again: BTreeSet::new(),
            written: BTreeMap::new(),
        }
    }

    pub fn stamp(&self, local: &Path) -> Option<Stamp> {
        self.copies.get(local)?.stamp
    }

    /// Whether `local` was saved and is not on the server.
    pub fn is_unsent(&self, local: &Path) -> bool {
        let written = self.written.get(local).copied();
        written.unwrap_or_else(|| self.copies.get(local).is_some_and(|c| c.unsent))
    }

    /// `local` is about to be written, to be sent then.
    pub fn is_written(&mut self, local: &Path) {
        let before = self.is_unsent(local);
        self.written.insert(local.to_path_buf(), before);
        self.change(local, |c| c.unsent = true);
    }

    /// After [`is_written`](Self::is_written): it was.
    pub fn was_written(&mut self, local: &Path) {
        self.written.remove(local);
    }

    /// After [`is_written`](Self::is_written): it was not, and is what it was.
    pub fn not_written(&mut self, local: &Path) {
        if let Some(before) = self.written.remove(local) {
            self.change(local, |c| c.unsent = before);
        }
    }

    /// Whether the server may have only a part of `local`.
    pub fn may_be_cut(&self, local: &Path) -> bool {
        self.is_unsent(local) || self.cut.contains(local)
    }

    pub fn is_sending(&self) -> bool {
        !self.sending.is_empty()
    }

    fn marks(&self) -> PathBuf {
        self.file.with_file_name(SENDING)
    }

    /// Whether another process sends copies to a server.
    pub fn others_send(&self) -> bool {
        leaving::held(&self.marks(), SENDING)
    }

    /// Another process may have sent some since this one started.
    pub fn read_again(&mut self) {
        for (path, copy) in read(&self.file) {
            if path.is_file() && !self.sending.contains_key(&path) {
                self.copies.insert(path, copy);
            }
        }
    }

    /// The program ends with copies on their way: they are, until the
    /// process is gone.
    pub fn cut_off(&mut self) {
        if let Some(mark) = self.mark.take() {
            mark.stays();
        }
    }

    /// The copies that an earlier start did not get to the server.
    pub fn left(&self) -> Vec<PathBuf> {
        let left = |(p, c): (&PathBuf, &Copy)| {
            let waits = !self.sending.contains_key(p) && !self.written.contains_key(p);
            (c.unsent && waits).then(|| p.clone())
        };
        self.copies.iter().filter_map(left).collect()
    }

    fn change(&mut self, local: &Path, f: impl FnOnce(&mut Copy)) {
        let mut copy = self.copies.get(local).copied().unwrap_or_default();
        f(&mut copy);
        if self.copies.insert(local.to_path_buf(), copy) == Some(copy) {
            return;
        }
        // another window may have written down its own since
        let mut all = read(&self.file);
        all.insert(local.to_path_buf(), copy);
        let dir = self.file.parent().unwrap_or(Path::new(""));
        let copies: serde_json::Map<String, Value> = all
            .iter()
            .filter(|(p, _)| self.copies.contains_key(*p) || p.is_file())
            .filter_map(|(p, c)| {
                let name = p.strip_prefix(dir).ok()?.to_str()?.to_owned();
                let mut v = json!({});
                if let Some(s) = c.stamp {
                    v = json!({"size": s.size, "mtime": s.mtime});
                }
                if c.unsent {
                    v["unsent"] = json!(true);
                }
                Some((name, v))
            })
            .collect();
        let _ = std::fs::create_dir_all(dir);
        let _ = nex_core::safe_write::write(&self.file, json!({"copies": copies}).to_string());
    }

    /// The server has, or had, the file like this.
    pub fn set_stamp(&mut self, local: &Path, stamp: Option<Stamp>) {
        self.change(local, |c| c.stamp = stamp);
    }

    /// The copy is on its way.
    pub fn begin(&mut self, local: &Path) {
        self.again.remove(local);
        if self.mark.is_none() {
            self.mark = Mark::new(&self.marks(), SENDING);
        }
        *self.sending.entry(local.to_path_buf()).or_default() += 1;
        self.change(local, |c| c.unsent = true);
    }

    /// After [`begin`](Self::begin): an earlier start began it.
    pub fn begun_before(&mut self, local: &Path) {
        self.again.insert(local.to_path_buf());
    }

    pub fn is_begun_before(&self, local: &Path) -> bool {
        self.again.contains(local)
    }

    fn one_less(&mut self, local: &Path) -> bool {
        let n = self.sending.get(local).map_or(0, |n| n - 1);
        match n {
            0 => drop(self.sending.remove(local)),
            _ => drop(self.sending.insert(local.to_path_buf(), n)),
        }
        n == 0
    }

    /// (once the file says what became of them)
    fn let_go(&mut self) {
        if self.sending.is_empty() {
            self.mark = None;
        }
    }

    /// Nothing is left to send of `local`, but for what is being written.
    fn settle(&mut self, local: &Path, settled: bool, f: impl FnOnce(&mut Copy)) {
        let written = self.written.get_mut(local);
        let goes_on = written.is_some();
        if let Some(before) = written {
            *before &= !settled;
        }
        self.change(local, |c| {
            f(c);
            c.unsent &= !settled || goes_on;
        });
    }

    /// It has arrived.
    pub fn arrived(&mut self, local: &Path, stamp: Option<Stamp>) {
        let last = self.one_less(local);
        self.cut.remove(local);
        self.settle(local, last, |c| c.stamp = stamp);
        self.let_go();
    }

    /// It has not. `told`: a document that is open has it as a change that
    /// is not saved, and it is for that to be saved again.
    pub fn failed(&mut self, local: &Path, told: bool) {
        let last = self.one_less(local);
        self.cut.insert(local.to_path_buf());
        self.settle(local, told && last, |_| {});
        self.let_go();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_did_not_arrive_is_known_at_the_next_start() {
        let dir = std::env::temp_dir().join(format!("nex-kept-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("me@host")).unwrap();
        let file = |name: &str| {
            let path = dir.join("me@host").join(name);
            std::fs::write(&path, "x").unwrap();
            path
        };
        let (a, b, c) = (file("a"), file("b"), file("c"));
        let stamp = |size| Some(Stamp { size, mtime: 7 });
        let mut kept = Kept::of(&dir);
        for path in [&a, &b, &c] {
            kept.set_stamp(path, stamp(1));
            kept.begin(path);
        }
        // saved twice in a row: the second is still on its way
        kept.begin(&a);
        kept.arrived(&a, stamp(2));
        assert!(kept.is_unsent(&a) && kept.is_sending());
        kept.arrived(&b, stamp(3));
        kept.failed(&c, true);
        // (another window)
        let mut other = Kept::of(&dir);
        other.set_stamp(&file("d"), stamp(4));
        kept.set_stamp(&b, stamp(5));

        let kept = Kept::of(&dir);
        assert_eq!(kept.left(), std::slice::from_ref(&a));
        assert_eq!(kept.stamp(&a), stamp(2));
        assert_eq!(kept.stamp(&b), stamp(5));
        assert_eq!(kept.stamp(&c), stamp(1));
        assert_eq!(kept.stamp(&dir.join("me@host/d")), stamp(4));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_copy_is_unsent_before_it_is_written() {
        let dir = std::env::temp_dir().join(format!("nex-kept-w-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("me@host")).unwrap();
        let a = dir.join("me@host/a");
        std::fs::write(&a, "x").unwrap();
        let next_start = || Kept::of(&dir).left() == std::slice::from_ref(&a);
        let mut kept = Kept::of(&dir);

        // it ends in the middle: the next start sends it, this one does not
        kept.is_written(&a);
        assert!(next_start() && !kept.is_unsent(&a) && kept.left().is_empty());
        // the disk was full
        kept.not_written(&a);
        assert!(!next_start() && !kept.is_unsent(&a));

        kept.is_written(&a);
        kept.was_written(&a);
        kept.begin(&a);
        // written again while the one before arrives
        kept.is_written(&a);
        kept.arrived(&a, None);
        assert!(next_start());
        kept.not_written(&a);
        assert!(!next_start());

        // one that was unsent before stays so
        kept.begin(&a);
        kept.failed(&a, false);
        kept.is_written(&a);
        kept.not_written(&a);
        assert!(next_start() && kept.is_unsent(&a));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
