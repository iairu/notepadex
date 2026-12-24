//! Reading two folders and finding what differs, and copying files from
//! one to the other.

use std::collections::BTreeMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::SystemTime;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    File,
    Folder,
    /// A symbolic link: compared by where it points, never followed.
    Link,
}

/// A file or folder of one side.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Meta {
    pub kind: Kind,
    pub len: u64,
    pub modified: Option<SystemTime>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Status {
    Same,
    Different,
    LeftOnly,
    RightOnly,
    /// It could not be read.
    Error,
}

/// A name in either folder, or in both.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    /// From the folders compared.
    pub rel: PathBuf,
    pub name: String,
    pub depth: usize,
    pub left: Option<Meta>,
    pub right: Option<Meta>,
    pub status: Status,
    /// The entry after the last one inside this folder.
    pub end: usize,
}

impl Entry {
    pub fn is_folder(&self) -> bool {
        [self.left, self.right]
            .into_iter()
            .flatten()
            .all(|m| m.kind == Kind::Folder)
    }

    /// A folder on one side and a file on the other.
    pub fn mixed(&self) -> bool {
        matches!((self.left, self.right), (Some(a), Some(b)) if a.kind != b.kind)
    }

    pub fn side(&self, right: bool) -> Option<Meta> {
        if right {
            self.right
        } else {
            self.left
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Options {
    /// Names left out, with `*` and `?`, separated by `;`.
    pub exclude: String,
    /// Texts that differ in their line endings alone are the same.
    pub ignore_eol: bool,
}

impl Default for Options {
    fn default() -> Self {
        Options {
            exclude: ".git;.svn;.hg;.DS_Store;Thumbs.db".into(),
            ignore_eol: false,
        }
    }
}

/// How far a comparison is, and whether to give up.
#[derive(Default)]
pub struct Progress {
    pub seen: AtomicUsize,
    pub stop: AtomicBool,
}

pub fn meta_of(path: &Path) -> Option<Meta> {
    let m = std::fs::symlink_metadata(path).ok()?;
    let kind = if m.file_type().is_symlink() {
        Kind::Link
    } else if m.is_dir() {
        Kind::Folder
    } else {
        Kind::File
    };
    Some(Meta {
        kind,
        len: if kind == Kind::File { m.len() } else { 0 },
        modified: m.modified().ok(),
    })
}

/// Names that differ in case alone are one file on Windows and macOS.
fn key(name: &str) -> String {
    if cfg!(any(windows, target_os = "macos")) {
        name.to_lowercase()
    } else {
        name.to_string()
    }
}

/// The names in a folder that are not left out: key, name as written.
fn names(dir: &Path, exclude: &[&str]) -> std::io::Result<Vec<(String, std::ffi::OsString)>> {
    let mut out = Vec::new();
    for e in std::fs::read_dir(dir)? {
        let name = e?.file_name();
        let text = name.to_string_lossy();
        if !exclude
            .iter()
            .any(|p| crate::cmdline::wildcard_match(p, &text))
        {
            out.push((key(&text), name));
        }
    }
    Ok(out)
}

/// Everything in the two folders, folders first and by name, each folder
/// followed by what is in it. None when stopped.
pub fn scan(left: &Path, right: &Path, o: &Options, progress: &Progress) -> Option<Vec<Entry>> {
    let exclude: Vec<&str> = o
        .exclude
        .split(';')
        .map(str::trim)
        .filter(|p| !p.is_empty())
        .collect();
    let mut out = Vec::new();
    walk(
        left,
        right,
        Path::new(""),
        0,
        (true, true),
        &exclude,
        o,
        progress,
        &mut out,
    )?;
    Some(out)
}

/// Adds what is in folder `rel`; returns whether any of it differs.
#[allow(clippy::too_many_arguments)]
fn walk(
    left: &Path,
    right: &Path,
    rel: &Path,
    depth: usize,
    on: (bool, bool),
    exclude: &[&str],
    o: &Options,
    progress: &Progress,
    out: &mut Vec<Entry>,
) -> Option<Status> {
    let mut found: BTreeMap<String, [Option<std::ffi::OsString>; 2]> = BTreeMap::new();
    let mut status = Status::Same;
    for (side, root, there) in [(0, left, on.0), (1, right, on.1)] {
        if !there {
            continue;
        }
        match names(&root.join(rel), exclude) {
            Ok(list) => {
                for (k, n) in list {
                    found.entry(k).or_default()[side] = Some(n);
                }
            }
            Err(_) => status = Status::Error,
        }
    }
    let mut list: Vec<Entry> = Vec::with_capacity(found.len());
    for [a, b] in found.into_values() {
        let name = a.as_ref().or(b.as_ref())?.clone();
        let at = |root: &Path, n: &Option<std::ffi::OsString>| {
            n.as_ref().and_then(|n| meta_of(&root.join(rel).join(n)))
        };
        let (l, r) = (at(left, &a), at(right, &b));
        if l.is_none() && r.is_none() {
            continue;
        }
        list.push(Entry {
            rel: rel.join(&name),
            name: name.to_string_lossy().into_owned(),
            depth,
            left: l,
            right: r,
            status: Status::Same,
            end: 0,
        });
    }
    list.sort_by(|a, b| {
        (!a.is_folder(), a.name.to_lowercase(), &a.name).cmp(&(
            !b.is_folder(),
            b.name.to_lowercase(),
            &b.name,
        ))
    });
    for mut e in list {
        if progress.stop.load(Ordering::Relaxed) {
            return None;
        }
        progress.seen.fetch_add(1, Ordering::Relaxed);
        let i = out.len();
        let rel = e.rel.clone();
        e.status = own_status(left, right, &e, o);
        let folder = e.is_folder();
        let on = (e.left.is_some(), e.right.is_some());
        out.push(e);
        if folder {
            let inside = walk(left, right, &rel, depth + 1, on, exclude, o, progress, out)?;
            if out[i].status == Status::Same {
                out[i].status = inside;
            }
        }
        out[i].end = out.len();
        if out[i].status != Status::Same && status == Status::Same {
            status = Status::Different;
        }
    }
    Some(status)
}

/// The status of an entry without what is inside it.
fn own_status(left: &Path, right: &Path, e: &Entry, o: &Options) -> Status {
    match (e.left, e.right) {
        (Some(_), None) => Status::LeftOnly,
        (None, Some(_)) => Status::RightOnly,
        (Some(a), Some(b)) if a.kind == b.kind => {
            let (l, r) = (left.join(&e.rel), right.join(&e.rel));
            match a.kind {
                Kind::Folder => Status::Same,
                Kind::Link => {
                    if std::fs::read_link(l).ok() == std::fs::read_link(r).ok() {
                        Status::Same
                    } else {
                        Status::Different
                    }
                }
                Kind::File if a.len != b.len && !o.ignore_eol => Status::Different,
                Kind::File => match same_content(&l, &r, a.len == b.len, o.ignore_eol) {
                    Ok(true) => Status::Same,
                    Ok(false) => Status::Different,
                    Err(_) => Status::Error,
                },
            }
        }
        _ => Status::Different,
    }
}

/// Files up to this size are read whole to compare them without their line
/// endings.
const MAX_TEXT: u64 = 64 << 20;

fn same_content(a: &Path, b: &Path, same_len: bool, ignore_eol: bool) -> std::io::Result<bool> {
    if same_len && same_bytes(a, b)? {
        return Ok(true);
    }
    if !ignore_eol
        || std::fs::metadata(a)?.len() > MAX_TEXT
        || std::fs::metadata(b)?.len() > MAX_TEXT
    {
        return Ok(false);
    }
    let (a, b) = (std::fs::read(a)?, std::fs::read(b)?);
    if is_binary(&a) || is_binary(&b) {
        return Ok(false);
    }
    // every byte but a \r before a \n
    let text = |v: &[u8]| -> Vec<u8> {
        v.iter()
            .enumerate()
            .filter(|&(i, &c)| c != b'\r' || v.get(i + 1) != Some(&b'\n'))
            .map(|(_, &c)| c)
            .collect()
    };
    Ok(text(&a) == text(&b))
}

fn same_bytes(a: &Path, b: &Path) -> std::io::Result<bool> {
    const N: usize = 128 << 10;
    let (mut a, mut b) = (std::fs::File::open(a)?, std::fs::File::open(b)?);
    let (mut x, mut y) = (Vec::with_capacity(N), Vec::with_capacity(N));
    loop {
        x.clear();
        y.clear();
        a.by_ref().take(N as u64).read_to_end(&mut x)?;
        b.by_ref().take(N as u64).read_to_end(&mut y)?;
        if x != y {
            return Ok(false);
        }
        if x.is_empty() {
            return Ok(true);
        }
    }
}

/// Whether the start of a file is not text (UTF-16 with a mark is).
pub fn is_binary(bytes: &[u8]) -> bool {
    let head = &bytes[..bytes.len().min(8000)];
    !head.starts_with(&[0xFF, 0xFE]) && !head.starts_with(&[0xFE, 0xFF]) && head.contains(&0)
}

/// Looks at one file again after it was saved. False when it is not among
/// the entries.
pub fn update(list: &mut [Entry], left: &Path, right: &Path, rel: &Path, o: &Options) -> bool {
    let Some(i) = list.iter().position(|e| e.rel == rel) else {
        return false;
    };
    let mut e = list[i].clone();
    e.left = meta_of(&left.join(rel));
    e.right = meta_of(&right.join(rel));
    if e.is_folder() || (e.left.is_none() && e.right.is_none()) {
        return false;
    }
    e.status = own_status(left, right, &e, o);
    list[i] = e;
    // the folders around it, from the inside out
    for p in (0..i).rev() {
        if list[p].end <= i || list[p].left.is_none() || list[p].right.is_none() {
            continue;
        }
        let inside = &list[p + 1..list[p].end];
        list[p].status = if inside.iter().all(|e| e.status == Status::Same) {
            Status::Same
        } else {
            Status::Different
        };
    }
    true
}

// ---- copying --------------------------------------------------------------------

/// A file or folder to copy.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Copy {
    pub rel: PathBuf,
    pub kind: Kind,
    /// What was there when the folders were compared: replaced.
    pub replaces: Option<Meta>,
}

/// What copying the entries `picked` to a side does: every file of them
/// that is not the same there, and the folders those need. The second
/// value counts what cannot be copied (a file where the other side has a
/// folder).
pub fn plan(list: &[Entry], picked: &[usize], to_right: bool) -> (Vec<Copy>, usize) {
    let mut wanted = vec![false; list.len()];
    for &i in picked {
        if i < list.len() {
            let end = list[i].end.max(i + 1);
            wanted[i..end].iter_mut().for_each(|w| *w = true);
        }
    }
    let mut out = Vec::new();
    let mut cannot = 0;
    for (e, _) in list.iter().zip(wanted).filter(|(_, w)| *w) {
        let Some(from) = e.side(!to_right) else {
            continue;
        };
        let to = e.side(to_right);
        if e.mixed() {
            cannot += 1;
        } else if from.kind == Kind::Folder {
            if to.is_none() {
                out.push(Copy {
                    rel: e.rel.clone(),
                    kind: from.kind,
                    replaces: None,
                });
            }
        } else if e.status != Status::Same {
            out.push(Copy {
                rel: e.rel.clone(),
                kind: from.kind,
                replaces: to,
            });
        }
    }
    (out, cannot)
}

/// Carries out one copy. `keep` gets the path of a file about to be
/// replaced. Refuses when the target is no longer what was compared.
pub fn copy(
    from: &Path,
    to: &Path,
    c: &Copy,
    keep: &dyn Fn(&Path) -> Result<(), String>,
) -> Result<(), String> {
    let (from, to) = (from.join(&c.rel), to.join(&c.rel));
    let err = |e: std::io::Error| format!("{}: {e}", to.display());
    if c.kind == Kind::Folder {
        return std::fs::create_dir_all(&to).map_err(err);
    }
    if meta_of(&to) != c.replaces {
        return Err(format!(
            "{}: changed since the folders were compared",
            to.display()
        ));
    }
    if let Some(dir) = to.parent() {
        std::fs::create_dir_all(dir).map_err(err)?;
    }
    if c.kind == Kind::Link {
        if c.replaces.is_some() {
            std::fs::remove_file(&to).map_err(err)?;
        }
        return link(&std::fs::read_link(&from).map_err(err)?, &to).map_err(err);
    }
    if c.replaces.is_some() {
        keep(&to)?;
    }
    std::fs::copy(&from, &to).map_err(err)?;
    // the copy is as old as the original, so the two look alike
    if let Ok(time) = std::fs::metadata(&from).and_then(|m| m.modified()) {
        if let Ok(f) = std::fs::File::options().write(true).open(&to) {
            let _ = f.set_modified(time);
        }
    }
    Ok(())
}

#[cfg(unix)]
fn link(target: &Path, at: &Path) -> std::io::Result<()> {
    std::os::unix::fs::symlink(target, at)
}

#[cfg(windows)]
fn link(target: &Path, at: &Path) -> std::io::Result<()> {
    std::os::windows::fs::symlink_file(target, at)
}

#[cfg(not(any(unix, windows)))]
fn link(_: &Path, _: &Path) -> std::io::Result<()> {
    Err(std::io::Error::other("no symbolic links here"))
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Dirs(PathBuf);

    impl Drop for Dirs {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    impl Dirs {
        fn new(name: &str, files: &[(&str, &str)]) -> Dirs {
            let d = std::env::temp_dir().join(format!("nex-folders-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&d);
            for side in ["l", "r"] {
                std::fs::create_dir_all(d.join(side)).unwrap();
            }
            for (path, text) in files {
                let p = d.join(path);
                std::fs::create_dir_all(p.parent().unwrap()).unwrap();
                std::fs::write(p, text).unwrap();
            }
            Dirs(d)
        }

        fn l(&self) -> PathBuf {
            self.0.join("l")
        }

        fn r(&self) -> PathBuf {
            self.0.join("r")
        }

        fn scan(&self, o: &Options) -> Vec<Entry> {
            scan(&self.l(), &self.r(), o, &Progress::default()).unwrap()
        }
    }

    fn brief(list: &[Entry]) -> Vec<(String, Status)> {
        list.iter()
            .map(|e| (e.rel.to_string_lossy().replace('\\', "/"), e.status))
            .collect()
    }

    fn tree(name: &str) -> Dirs {
        Dirs::new(
            name,
            &[
                ("l/same.txt", "x"),
                ("r/same.txt", "x"),
                ("l/b.txt", "one"),
                ("r/b.txt", "second"),
                ("l/src/deep/new.rs", "n"),
                ("l/src/lib.rs", "a\nb\n"),
                ("r/src/lib.rs", "a\r\nb\r\n"),
                ("r/old/gone.txt", "g"),
                ("l/.git/HEAD", "1"),
                ("r/.git/HEAD", "2"),
            ],
        )
    }

    #[test]
    fn finds_what_differs() {
        use Status::*;
        let d = tree("scan");
        let list = d.scan(&Options::default());
        let want = [
            ("old", RightOnly),
            ("old/gone.txt", RightOnly),
            ("src", Different),
            ("src/deep", LeftOnly),
            ("src/deep/new.rs", LeftOnly),
            ("src/lib.rs", Different),
            ("b.txt", Different),
            ("same.txt", Same),
        ];
        assert_eq!(brief(&list), want.map(|(p, s)| (p.to_string(), s)));
        assert_eq!((list[2].end, list[3].end, list[5].depth), (6, 5, 1));
        // line endings alone, and names left out
        let list = d.scan(&Options {
            exclude: ".git; deep ;OLD".into(),
            ignore_eol: true,
        });
        let want = [
            ("src", Same),
            ("src/lib.rs", Same),
            ("b.txt", Different),
            ("same.txt", Same),
        ];
        assert_eq!(brief(&list), want.map(|(p, s)| (p.to_string(), s)));
    }

    #[test]
    fn copies_both_ways() {
        let d = tree("copy");
        let o = Options::default();
        let mut list = d.scan(&o);
        // the folder src to the right: its new file and folder, and lib.rs
        let (ops, cannot) = plan(&list, &[2, 5], true);
        assert_eq!((ops.len(), cannot), (3, 0));
        let kept = std::cell::RefCell::new(Vec::new());
        for c in &ops {
            copy(&d.l(), &d.r(), c, &|p| {
                kept.borrow_mut().push(std::fs::read_to_string(p).unwrap());
                Ok(())
            })
            .unwrap();
        }
        assert_eq!(*kept.borrow(), ["a\r\nb\r\n"]);
        assert_eq!(
            std::fs::read_to_string(d.r().join("src/deep/new.rs")).unwrap(),
            "n"
        );
        // b.txt to the left
        let (ops, _) = plan(&list, &[6], false);
        copy(&d.r(), &d.l(), &ops[0], &|_| Ok(())).unwrap();
        assert_eq!(
            std::fs::read_to_string(d.l().join("b.txt")).unwrap(),
            "second"
        );
        // the target is not what was compared any more
        assert!(copy(&d.r(), &d.l(), &ops[0], &|_| Ok(())).is_err());
        assert!(update(&mut list, &d.l(), &d.r(), Path::new("b.txt"), &o));
        assert_eq!(list[6].status, Status::Same);
        // what is only on the other side is left alone
        assert!(plan(&list, &[0], true).0.is_empty());
        let after = d.scan(&o);
        assert!(after[2..].iter().all(|e| e.status == Status::Same));
    }

    #[test]
    fn a_saved_file_changes_its_folders() {
        let d = tree("update");
        let o = Options {
            ignore_eol: true,
            exclude: ".git;deep".into(),
        };
        let mut list = d.scan(&o);
        let rel = Path::new("src").join("lib.rs");
        let src = list.iter().position(|e| e.name == "src").unwrap();
        assert_eq!(list[src].status, Status::Same);
        std::fs::write(d.r().join(&rel), "other").unwrap();
        assert!(update(&mut list, &d.l(), &d.r(), &rel, &o));
        assert_eq!(list[src].status, Status::Different);
        assert!(!update(&mut list, &d.l(), &d.r(), Path::new("new"), &o));
    }

    #[test]
    fn a_file_is_not_copied_over_a_folder() {
        let d = Dirs::new("mixed", &[("l/x", "file"), ("r/x/in.txt", "t")]);
        let list = d.scan(&Options::default());
        assert!(list[0].mixed() && list[0].status == Status::Different);
        assert_eq!(plan(&list, &[0], true), (Vec::new(), 1));
        assert_eq!(plan(&list, &[0], false), (Vec::new(), 1));
    }

    #[cfg(unix)]
    #[test]
    fn links_are_not_followed() {
        let d = Dirs::new("links", &[("l/a/f", "1")]);
        std::os::unix::fs::symlink("..", d.l().join("loop")).unwrap();
        let list = d.scan(&Options::default());
        assert_eq!(list.len(), 3);
        let i = list.iter().position(|e| e.name == "loop").unwrap();
        let (ops, _) = plan(&list, &[i], true);
        copy(&d.l(), &d.r(), &ops[0], &|_| Ok(())).unwrap();
        assert_eq!(
            std::fs::read_link(d.r().join("loop")).unwrap(),
            Path::new("..")
        );
    }
}
