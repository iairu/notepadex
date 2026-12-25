//! What a disk may have after a power cut.
//!
//! A write, a new name or a removal is in memory first. The system puts it
//! on the disk later, in an order of its own, unless the program waits for
//! that (`fsync`). When a program is killed all of it still gets there; when
//! the power goes, what is only in memory is gone.
//!
//! [`super::disk`] writes down what the program did. From that and the
//! files as they were before ([`Files::of`]), [`after`] makes one of the
//! many states the disk may be in:
//!
//! * Names (new files and folders, renames, removals) get to the disk in
//!   their order, up to some moment. With [`Disk::Journal`] (ext4, XFS,
//!   NTFS), flushing anything brings all earlier names along. With
//!   [`Disk::Loose`] (Btrfs, F2FS), flushing a file brings its own name and
//!   flushing a folder the names in it, before any other.
//! * What is in a file that was not flushed is there, or not, or a part of
//!   it, or zeros in its place, whatever became of its name.

use nex_damaged::Rng;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// A step on the disk. Paths are below the home; files that are open go by
/// their number on the disk; times are those a file has after the step.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum Op {
    /// To write into it. It is made when it is not there.
    Open {
        path: String,
        inode: u64,
        /// What was in it is gone.
        empty: bool,
        time: i64,
    },
    Write {
        inode: u64,
        at: u64,
        time: i64,
    },
    Cut {
        inode: u64,
        len: u64,
        time: i64,
    },
    /// All of the first `upto` steps on this file are on the disk.
    Flush {
        inode: u64,
        upto: usize,
    },
    FlushFolder {
        path: String,
        upto: usize,
    },
    Rename {
        from: String,
        to: String,
    },
    Link {
        from: String,
        to: String,
    },
    Remove {
        path: String,
    },
    Folder {
        path: String,
    },
    /// Not a step: the test says something.
    Said(String),
}

pub struct Step {
    /// Another program did it, long enough ago to be on the disk.
    others: bool,
    pub op: Op,
    bytes: Vec<u8>,
}

/// The steps in a record. The last one may be cut short.
pub fn read(record: &Path) -> Vec<Step> {
    let all = std::fs::read(record).unwrap_or_default();
    let mut rest = &all[..];
    let mut steps = Vec::new();
    let mut one = || {
        let (len, more) = rest.split_first_chunk::<4>()?;
        let (head, more) = more.split_at_checked(u32::from_le_bytes(*len) as usize)?;
        let (len, more) = more.split_first_chunk::<8>()?;
        let (bytes, more) = more.split_at_checked(u64::from_le_bytes(*len) as usize)?;
        let (others, op) = serde_json::from_slice(head).ok()?;
        rest = more;
        let bytes = bytes.to_vec();
        Some(Step { others, op, bytes })
    };
    while let Some(step) = one() {
        steps.push(step);
    }
    steps
}

/// The order in which names get to the disk.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Disk {
    Journal,
    Loose,
}

// ----- files ---------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq)]
struct Content {
    bytes: Vec<u8>,
    time: i64,
}

/// All files and folders below a folder, by their paths there. None: a
/// folder.
#[derive(Clone, Default)]
pub struct Files(BTreeMap<String, Option<Content>>);

fn since_1970(t: SystemTime) -> i64 {
    t.duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos() as i64)
}

impl Files {
    pub fn of(home: &Path) -> Files {
        let mut files = Files::default();
        let mut folders = vec![(home.to_path_buf(), String::new())];
        while let Some((folder, at)) = folders.pop() {
            for e in std::fs::read_dir(folder).into_iter().flatten().flatten() {
                let path = format!("{at}{}", e.file_name().to_string_lossy());
                let Ok(meta) = e.metadata() else { continue };
                if meta.is_dir() {
                    folders.push((e.path(), format!("{path}/")));
                    files.0.insert(path, None);
                } else if meta.is_file() {
                    let bytes = std::fs::read(e.path()).unwrap_or_default();
                    let time = meta.modified().map_or(0, since_1970);
                    files.0.insert(path, Some(Content { bytes, time }));
                }
            }
        }
        files
    }

    /// Makes `home` have these files and nothing else. What it has already
    /// stays as it is.
    pub fn put(&self, home: &Path) {
        let there = Files::of(home);
        for (path, content) in there.0.iter().rev() {
            let same_kind = self
                .0
                .get(path)
                .is_some_and(|c| c.is_some() == content.is_some());
            if !same_kind {
                let path = home.join(path);
                match content {
                    Some(_) => std::fs::remove_file(path).unwrap(),
                    None => std::fs::remove_dir_all(path).unwrap(),
                }
            }
        }
        for (path, content) in &self.0 {
            if there.0.get(path) == Some(content) {
                continue;
            }
            let path = home.join(path);
            match content {
                None => std::fs::create_dir_all(path).unwrap(),
                Some(c) => {
                    std::fs::write(&path, &c.bytes).unwrap();
                    let file = std::fs::File::options().write(true).open(&path).unwrap();
                    let time = UNIX_EPOCH + Duration::from_nanos(c.time.max(0) as u64);
                    file.set_modified(time).unwrap();
                }
            }
        }
    }
}

// ----- what the steps did ----------------------------------------------------------

/// The number of a file or folder; the home is 0.
type Node = usize;

/// A name in a folder.
type Name = (Node, String);

#[derive(Clone, Debug)]
struct Change {
    /// The number of its step.
    at: usize,
    others: bool,
    node: Node,
    from: Option<Name>,
    to: Option<Name>,
}

#[derive(Clone, Default)]
struct File {
    before: Option<Content>,
    /// The steps on its content.
    steps: Vec<usize>,
    /// Those before this one are on the disk.
    flushed: usize,
}

#[derive(Clone, Default)]
struct Tree(BTreeMap<Name, Node>);

impl Tree {
    fn change(&mut self, c: &Change) {
        if let Some(from) = &c.from {
            if self.0.get(from) == Some(&c.node) {
                self.0.remove(from);
            }
        }
        if let Some(to) = &c.to {
            self.0.insert(to.clone(), c.node);
        }
    }

    fn find(&self, path: &str) -> Option<Node> {
        let mut parts = path.split('/').filter(|p| !p.is_empty());
        parts.try_fold(0, |node, part| {
            self.0.get(&(node, part.to_owned())).copied()
        })
    }

    fn name(&self, path: &str) -> Option<Name> {
        let (folder, name) = path.rsplit_once('/').unwrap_or(("", path));
        Some((self.find(folder)?, name.to_owned()))
    }
}

struct Told<'a> {
    steps: &'a [Step],
    before: Tree,
    now: Tree,
    /// None: a folder.
    nodes: Vec<Option<File>>,
    changes: Vec<Change>,
    /// The changes of names that a flush brought to the disk by itself.
    own: HashSet<usize>,
    /// The steps before this one were there when something was flushed.
    flushed: usize,
}

impl<'a> Told<'a> {
    fn of(before: &Files, steps: &'a [Step]) -> Told<'a> {
        let mut t = Told {
            steps,
            before: Tree::default(),
            now: Tree::default(),
            nodes: vec![None],
            changes: Vec::new(),
            own: HashSet::new(),
            flushed: 0,
        };
        // (a folder comes before what is in it)
        for (path, content) in &before.0 {
            let name = t.before.name(path).expect("its folder");
            t.before.0.insert(name, t.nodes.len());
            t.nodes.push(content.as_ref().map(|c| File {
                before: Some(c.clone()),
                ..File::default()
            }));
        }
        t.now = t.before.clone();
        let mut open = HashMap::new();
        for (at, step) in steps.iter().enumerate() {
            // (a file that was not seen being opened, or a name in a folder
            // another program made)
            let _ = t.step(at, step, &mut open);
        }
        t
    }

    fn change(&mut self, at: usize, node: Node, from: Option<Name>, to: Option<Name>) {
        let others = self.steps[at].others;
        let c = Change {
            at,
            others,
            node,
            from,
            to,
        };
        self.now.change(&c);
        self.changes.push(c);
    }

    fn step(&mut self, at: usize, step: &Step, open: &mut HashMap<u64, Node>) -> Option<()> {
        let content = |t: &mut Told, inode: &u64| {
            let file = t.nodes[*open.get(inode)?].as_mut()?;
            file.steps.push(at);
            if step.others {
                file.flushed = at + 1;
            }
            Some(())
        };
        match &step.op {
            Op::Open {
                path, inode, empty, ..
            } => {
                let node = match self.now.find(path) {
                    Some(node) => node,
                    None => {
                        let name = self.now.name(path)?;
                        self.nodes.push(Some(File::default()));
                        self.change(at, self.nodes.len() - 1, None, Some(name));
                        self.nodes.len() - 1
                    }
                };
                open.insert(*inode, node);
                if *empty {
                    let file = self.nodes[node].as_mut()?;
                    file.steps.push(at);
                    if step.others {
                        file.flushed = at + 1;
                    }
                }
            }
            Op::Write { inode, .. } | Op::Cut { inode, .. } => content(self, inode)?,
            Op::Flush { inode, upto } => {
                let node = *open.get(inode)?;
                let file = self.nodes[node].as_mut()?;
                file.flushed = file.flushed.max(*upto);
                self.flushed = self.flushed.max(*upto);
                self.brings_name(node, *upto);
            }
            Op::FlushFolder { path, upto } => {
                let node = self.now.find(path)?;
                self.flushed = self.flushed.max(*upto);
                self.brings_name(node, *upto);
                let here = |name: &Option<Name>| name.as_ref().is_some_and(|n| n.0 == node);
                let all = self.changes.iter().filter(|c| c.at < *upto);
                let all = all.filter(|c| here(&c.from) || here(&c.to)).map(|c| c.at);
                self.own.extend(all);
            }
            Op::Rename { from, to } => {
                let node = self.now.find(from)?;
                let names = (self.now.name(from)?, self.now.name(to)?);
                self.change(at, node, Some(names.0), Some(names.1));
            }
            Op::Link { from, to } => {
                let node = self.now.find(from)?;
                let to = self.now.name(to)?;
                self.change(at, node, None, Some(to));
            }
            Op::Remove { path } => {
                let node = self.now.find(path)?;
                let name = self.now.name(path)?;
                self.change(at, node, Some(name), None);
            }
            Op::Folder { path } => {
                let name = self.now.name(path)?;
                self.nodes.push(None);
                self.change(at, self.nodes.len() - 1, None, Some(name));
            }
            Op::Said(_) => {}
        }
        Some(())
    }

    /// `node` was flushed: so are its newest name, and the folders above it.
    fn brings_name(&mut self, node: Node, upto: usize) {
        let mut changes = self.changes.iter().rev();
        let newest = changes.find(|c| c.node == node && c.at < upto && c.to.is_some());
        let Some((at, (folder, _))) = newest.and_then(|c| Some((c.at, c.to.clone()?))) else {
            return;
        };
        self.own.insert(at);
        self.brings_name(folder, upto);
    }

    /// The names up to step `upto`, and those that were flushed by
    /// themselves or that others made.
    fn tree(&self, upto: usize) -> Tree {
        let mut tree = self.before.clone();
        for c in &self.changes {
            if c.at < upto || c.others || self.own.contains(&c.at) {
                tree.change(c);
            }
        }
        tree
    }

    fn files(&self, tree: &Tree, mut content: impl FnMut(&File) -> Content) -> Files {
        let mut folders = vec![(0, String::new())];
        let mut files = Files::default();
        while let Some((folder, at)) = folders.pop() {
            let from = (folder, String::new());
            for ((_, name), &node) in tree.0.range(from..).take_while(|(n, _)| n.0 == folder) {
                let path = format!("{at}{name}");
                match &self.nodes[node] {
                    Some(file) => drop(files.0.insert(path, Some(content(file)))),
                    None => {
                        folders.push((node, format!("{path}/")));
                        files.0.insert(path, None);
                    }
                }
            }
        }
        files
    }

    /// Does the step `at` on `c`, or only the `part` of what it writes for
    /// which that is true.
    fn apply(&self, c: &mut Content, at: usize, mut part: impl FnMut(usize) -> bool) {
        const BLOCK: usize = 4096;
        let step = &self.steps[at];
        match step.op {
            Op::Open { time, .. } => {
                c.bytes.clear();
                c.time = time;
            }
            Op::Cut { len, time, .. } => {
                c.bytes.resize(len as usize, 0);
                c.time = time;
            }
            Op::Write { at, time, .. } => {
                let (at, end) = (at as usize, at as usize + step.bytes.len());
                if c.bytes.len() < end {
                    c.bytes.resize(end, 0);
                }
                let mut from = at;
                while from < end {
                    let to = (from / BLOCK * BLOCK + BLOCK).min(end);
                    if part(from / BLOCK) {
                        c.bytes[from..to].copy_from_slice(&step.bytes[from - at..to - at]);
                    }
                    from = to;
                }
                c.time = time;
            }
            _ => {}
        }
    }

    /// What is in `file` after its steps before `upto`.
    fn content(&self, file: &File, upto: usize) -> Content {
        let mut c = file.before.clone().unwrap_or(Content {
            bytes: Vec::new(),
            time: 0,
        });
        for &at in file.steps.iter().take_while(|at| **at < upto) {
            self.apply(&mut c, at, |_| true);
        }
        c
    }

    /// What may be in `file` after the power cut.
    fn left(&self, file: &File, rng: &mut Rng) -> Content {
        let mut c = self.content(file, file.flushed);
        let rest: Vec<usize> = file
            .steps
            .iter()
            .copied()
            .filter(|at| *at >= file.flushed)
            .collect();
        if rest.is_empty() {
            return c;
        }
        let some = rng.below(rest.len() + 1);
        match rng.below(5) {
            0 => {}
            1 => rest.iter().for_each(|&at| self.apply(&mut c, at, |_| true)),
            2 => rest[..some]
                .iter()
                .for_each(|&at| self.apply(&mut c, at, |_| true)),
            // as long as it should be, without what should be in it
            3 => rest
                .iter()
                .for_each(|&at| self.apply(&mut c, at, |_| false)),
            _ => {
                let kept: HashMap<usize, bool> = HashMap::new();
                let kept = std::cell::RefCell::new(kept);
                for &at in &rest {
                    self.apply(&mut c, at, |block| {
                        *kept
                            .borrow_mut()
                            .entry(block)
                            .or_insert_with(|| rng.below(2) == 0)
                    });
                }
            }
        }
        c
    }
}

/// One of the states a disk may be in when the power goes after `steps`,
/// which began with the files `before`.
pub fn after(before: &Files, steps: &[Step], disk: Disk, rng: &mut Rng) -> Files {
    let told = Told::of(before, steps);
    let first = match disk {
        Disk::Journal => told.flushed,
        Disk::Loose => 0,
    };
    let upto = match rng.below(3) {
        0 => first,
        1 => steps.len(),
        _ => first + rng.below(steps.len() - first + 1),
    };
    let tree = told.tree(upto);
    let mut left: HashMap<*const File, Content> = HashMap::new();
    told.files(&tree, |file| {
        // (a file may have two names)
        let one = left.entry(file).or_insert_with(|| told.left(file, rng));
        one.clone()
    })
}

/// All that the steps did, as when the program is only killed.
pub fn all(before: &Files, steps: &[Step]) -> Files {
    let told = Told::of(before, steps);
    told.files(&told.now, |file| told.content(file, usize::MAX))
}

/// The files whose content is not what the steps say: written by another
/// program or in a way that is not seen.
pub fn unseen(told: &Files, home: &Files) -> Vec<String> {
    let bytes = |f: &Files, path: &str| f.0.get(path).map(|c| c.as_ref().map(|c| c.bytes.clone()));
    let paths: HashSet<&String> = told.0.keys().chain(home.0.keys()).collect();
    let differ = paths
        .into_iter()
        .filter(|p| bytes(told, p) != bytes(home, p));
    let mut differ: Vec<String> = differ.cloned().collect();
    differ.sort();
    differ
}

/// The power goes: `home`, where a program that began with `before` did
/// `steps` and was killed, gets one of the states the disk may be in.
pub fn cut(home: &Path, before: &Files, steps: &[Step], disk: Disk, rng: &mut Rng) {
    let now = Files::of(home);
    let told = all(before, steps);
    let mut left = after(before, steps, disk, rng);
    for (path, content) in &mut left.0 {
        // the times a program set itself are not in the record
        if let (Some(c), Some(Some(n))) = (content, now.0.get(path)) {
            if c.bytes == n.bytes {
                c.time = n.time;
            }
        }
    }
    for path in unseen(&told, &now) {
        match now.0.get(&path) {
            Some(content) => {
                let mut folder = Path::new(&path).parent();
                while let Some(f) = folder.filter(|f| *f != Path::new("")) {
                    left.0.insert(f.display().to_string(), None);
                    folder = f.parent();
                }
                left.0.insert(path, content.clone());
            }
            None => drop(left.0.remove(&path)),
        }
    }
    // (what was in a folder that is gone or is a file now)
    let folders: HashSet<PathBuf> = (left.0.iter())
        .filter(|(_, c)| c.is_none())
        .map(|(p, _)| PathBuf::from(p))
        .chain([PathBuf::new()])
        .collect();
    left.0
        .retain(|p, _| Path::new(p).parent().is_none_or(|f| folders.contains(f)));
    left.put(home);
}
