//! Files of the web app itself, held in memory: the installed extensions.
//! They are read like any other file, and never wait for the page.

use super::Item;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

#[derive(Debug, Default)]
pub struct Kept(BTreeMap<PathBuf, Vec<u8>>);

impl Kept {
    pub fn put(&mut self, path: PathBuf, bytes: Vec<u8>) {
        self.0.insert(path, bytes);
    }

    /// Removes a file, or a folder with everything in it.
    pub fn remove(&mut self, path: &Path) {
        self.0.retain(|p, _| !p.starts_with(path));
    }

    pub fn read(&self, path: &Path) -> Option<Vec<u8>> {
        self.0.get(path).cloned()
    }

    /// Whether `path` is a folder; none when there is no such thing.
    pub fn kind(&self, path: &Path) -> Option<bool> {
        // (the files of a folder follow its own place in the order)
        let (found, _) = self.0.range(path.to_path_buf()..).next()?;
        if found == path {
            Some(false)
        } else {
            found.starts_with(path).then_some(true)
        }
    }

    pub fn list(&self, dir: &Path) -> Vec<Item> {
        let mut out: Vec<Item> = Vec::new();
        for path in self.0.keys() {
            let Ok(rest) = path.strip_prefix(dir) else {
                continue;
            };
            let mut parts = rest.components();
            let Some(first) = parts.next() else { continue };
            let name = first.as_os_str().to_string_lossy().into_owned();
            if out.last().is_none_or(|i| i.name != name) {
                out.push(Item {
                    path: dir.join(&name),
                    hidden: super::dot_name(&name),
                    name,
                    dir: parts.next().is_some(),
                    link: false,
                    special: false,
                });
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files_and_the_folders_they_make() {
        let mut k = Kept::default();
        for p in ["/x/a/theme.json", "/x/a/lang/b/config.toml", "/x/ab/c"] {
            k.put(p.into(), p.as_bytes().to_vec());
        }
        assert_eq!(k.kind(Path::new("/x/a")), Some(true));
        assert_eq!(k.kind(Path::new("/x/a/theme.json")), Some(false));
        assert_eq!(k.kind(Path::new("/x/a/lang/b/config.toml")), Some(false));
        assert_eq!(k.kind(Path::new("/y")), None);
        assert_eq!(k.kind(Path::new("/x/a/z")), None);
        let names: Vec<(String, bool)> = k
            .list(Path::new("/x/a"))
            .into_iter()
            .map(|i| (i.name, i.dir))
            .collect();
        assert_eq!(
            names,
            [
                ("lang".to_string(), true),
                ("theme.json".to_string(), false)
            ]
        );
        k.remove(Path::new("/x/a"));
        assert_eq!(k.kind(Path::new("/x/a")), None);
        assert!(k.read(Path::new("/x/ab/c")).is_some());
    }
}
