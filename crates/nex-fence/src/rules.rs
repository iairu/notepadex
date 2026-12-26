//! Which paths are open: a list of places, of which the deepest one that
//! holds a path counts.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

/// From less to more.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Access {
    Closed,
    /// Reading, and running programs.
    Read,
    Write,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Rules {
    places: BTreeMap<PathBuf, Access>,
    /// Those that are open to this program and not to every one.
    own: BTreeSet<PathBuf>,
    /// Whether what is opened next is.
    pub for_one: bool,
}

/// A place that is open, as whole trees.
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) struct Opening {
    pub place: PathBuf,
    /// Open to this program and not to every one.
    pub own: bool,
    pub trees: Vec<(PathBuf, Access)>,
}

/// Where `path` really is. `None` when nothing is there: a rule needs
/// something to stand on.
pub(crate) fn real(path: &Path) -> Option<PathBuf> {
    std::fs::canonicalize(path).ok()
}

impl Rules {
    fn put(&mut self, path: PathBuf, access: Access) {
        if self.for_one {
            self.own.insert(path.clone());
        } else {
            self.own.remove(&path);
        }
        self.places.insert(path, access);
    }

    /// Closes `path`, whatever was said about it before.
    pub fn close(&mut self, path: &Path) {
        if let Some(p) = real(path) {
            self.places.insert(p, Access::Closed);
        }
    }

    /// Opens `path`, unless it was closed or opened further itself.
    pub fn open(&mut self, path: &Path, access: Access) {
        let Some(p) = real(path) else { return };
        match self.places.get(&p) {
            Some(Access::Closed) => {}
            Some(a) if *a >= access => {}
            _ => self.put(p, access),
        }
    }

    /// Opens `path` because the user named it: also when it was closed.
    pub fn insist(&mut self, path: &Path, access: Access) {
        let Some(p) = real(path) else { return };
        if self.places.get(&p).is_none_or(|a| *a < access) {
            self.put(p, access);
        }
    }

    /// Opens what is at `path` for reading at most.
    pub fn only_read(&mut self, path: &Path) {
        let Some(p) = real(path) else { return };
        if self.access(&p) == Access::Write {
            self.put(p, Access::Read);
        }
    }

    /// Forgets places that are only read inside one that is written.
    pub(crate) fn merge_tools(&mut self) {
        let inner: Vec<PathBuf> = self
            .places
            .iter()
            .filter(|(p, a)| {
                **a == Access::Read
                    && p.parent()
                        .is_some_and(|up| self.access(up) == Access::Write)
            })
            .map(|(p, _)| p.clone())
            .collect();
        for p in inner {
            self.places.remove(&p);
        }
    }

    /// What counts for `path`, given as it really is.
    pub fn access(&self, path: &Path) -> Access {
        path.ancestors()
            .find_map(|a| self.places.get(a).copied())
            .unwrap_or(Access::Read)
    }

    /// The places from the outermost in, so that a later one counts more.
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    pub(crate) fn outside_in(&self) -> Vec<(&Path, Access)> {
        let mut all: Vec<(&Path, Access)> =
            self.places.iter().map(|(p, a)| (p.as_path(), *a)).collect();
        all.sort_by_key(|(p, _)| p.components().count());
        all
    }

    /// The same rules for a system that can only open: whole trees that are
    /// open to at least the access given. Where a place holds one that is
    /// less open, the things in it are listed one by one instead, and
    /// nothing new can be made directly in it.
    #[cfg_attr(not(any(target_os = "linux", windows)), allow(dead_code))]
    pub(crate) fn openings(&self) -> Vec<Opening> {
        let open = self.places.iter().filter(|(_, a)| **a != Access::Closed);
        open.map(|(p, a)| {
            let mut trees = Vec::new();
            self.open_tree(p, *a, &mut trees);
            Opening {
                place: p.clone(),
                own: self.own.contains(p),
                trees,
            }
        })
        .collect()
    }

    fn open_tree(&self, dir: &Path, access: Access, out: &mut Vec<(PathBuf, Access)>) {
        let less = self
            .places
            .iter()
            .any(|(p, a)| *a < access && p != dir && p.starts_with(dir));
        if !less {
            out.push((dir.to_path_buf(), access));
            return;
        }
        for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            let path = entry.path();
            // a link leads to a place with a rule of its own
            let link = entry.file_type().is_ok_and(|t| t.is_symlink());
            if !link && !self.places.contains_key(&path) {
                self.open_tree(&path, access, out);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_deepest_place_counts() {
        let base = std::env::temp_dir().join(format!("nex-fence-rules-{}", std::process::id()));
        for d in ["home/project/src", "home/.ssh", "home/tools", "system"] {
            std::fs::create_dir_all(base.join(d)).unwrap();
        }
        std::fs::write(base.join("home/letter.txt"), "").unwrap();
        let base = real(&base).unwrap();
        let mut r = Rules::default();
        r.open(&base, Access::Read);
        r.close(&base.join("home"));
        r.close(&base.join("home/.ssh"));
        r.open(&base.join("home/.ssh"), Access::Read);
        r.open(&base.join("home/tools"), Access::Read);
        r.insist(&base.join("home/project"), Access::Write);
        assert_eq!(r.access(&base.join("home/project/src/a")), Access::Write);
        assert_eq!(r.access(&base.join("home/tools/x")), Access::Read);
        assert_eq!(r.access(&base.join("home/letter.txt")), Access::Closed);
        assert_eq!(r.access(&base.join("home/.ssh/id")), Access::Closed);
        assert_eq!(r.access(&base.join("system")), Access::Read);
        let trees = |r: &Rules| -> Vec<(PathBuf, Access)> {
            r.openings().into_iter().flat_map(|o| o.trees).collect()
        };
        let mut open = trees(&r);
        open.sort();
        assert_eq!(
            open,
            [
                (base.join("home/project"), Access::Write),
                (base.join("home/tools"), Access::Read),
                (base.join("system"), Access::Read),
            ]
        );
        r.open(&base.join("home/project/src"), Access::Read);
        r.merge_tools();
        assert_eq!(r.access(&base.join("home/project/src")), Access::Write);
        assert_eq!(r.access(&base.join("home/tools")), Access::Read);
        // the home folder as the project: its secrets stay closed
        r.insist(&base.join("home"), Access::Write);
        let open = trees(&r);
        assert!(open.contains(&(base.join("home/letter.txt"), Access::Write)));
        assert!(!open.iter().any(|(p, _)| p.ends_with(".ssh")));
        std::fs::remove_dir_all(&base).unwrap();
    }
}
