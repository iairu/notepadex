//! The files that profilers name: with other slashes, relative to a folder
//! they do not say, or only by their package.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// Folders of code that is not the project's own.
const OTHERS: &[&str] = &[
    "node_modules",
    "site-packages",
    "dist-packages",
    ".venv",
    "venv",
    ".tox",
    "vendor",
    "target",
    ".cargo",
    ".git",
];

pub struct Paths {
    root: PathBuf,
    found: HashMap<String, Option<PathBuf>>,
    /// The project's files by their names, once one had to be looked for.
    names: Option<HashMap<String, Vec<PathBuf>>>,
}

fn is_absolute(p: &str) -> bool {
    let b = p.as_bytes();
    p.starts_with('/')
        || p.starts_with('\\')
        || b.len() > 2 && b[1] == b':' && b[0].is_ascii_alphabetic()
}

/// Undoes the `%20` of an URL.
fn unescape(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        let code = (b[i] == b'%')
            .then(|| s.get(i + 1..i + 3))
            .flatten()
            .and_then(|h| u8::from_str_radix(h, 16).ok());
        match code {
            Some(c) => {
                out.push(c);
                i += 3;
            }
            None => {
                out.push(b[i]);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// A path without its `.` and `..`, with the slashes of this system.
pub fn tidy(p: &str) -> PathBuf {
    let p = if cfg!(windows) {
        p.replace('/', "\\")
    } else {
        p.to_string()
    };
    let mut out = PathBuf::new();
    for c in Path::new(&p).components() {
        match c {
            std::path::Component::CurDir => {}
            std::path::Component::ParentDir => {
                out.pop();
            }
            c => out.push(c),
        }
    }
    out
}

/// The path of a `file:` address, or the name as it is.
pub fn from_url(name: &str) -> String {
    let Some(rest) = name.strip_prefix("file://") else {
        // Vite's names of the files it serves
        return name.strip_prefix("/@fs").unwrap_or(name).to_string();
    };
    let rest = unescape(rest.split(['?', '#']).next().unwrap_or(rest));
    // file:///C:/x
    let drive = rest.as_bytes().get(2) == Some(&b':');
    match rest.strip_prefix('/') {
        Some(r) if drive => r.to_string(),
        _ => rest,
    }
}

impl Paths {
    pub fn new(root: &Path) -> Paths {
        Paths {
            root: root.to_path_buf(),
            found: HashMap::new(),
            names: None,
        }
    }

    /// The file of this name, when it is on this computer.
    pub fn find(&mut self, name: &str) -> Option<PathBuf> {
        if name.is_empty() || name.starts_with('<') || name.starts_with("node:") {
            return None;
        }
        if let Some(p) = self.found.get(name) {
            return p.clone();
        }
        let found = self.look(name);
        self.found.insert(name.to_string(), found.clone());
        found
    }

    fn look(&mut self, name: &str) -> Option<PathBuf> {
        let path = from_url(name);
        if path.contains("://") {
            return None;
        }
        let tidied = tidy(&path);
        if is_absolute(&path) {
            if tidied.is_file() {
                return Some(tidied);
            }
        } else {
            // a compiler was started in the project or above it
            let near = self.root.ancestors().take(6).map(|d| d.join(&tidied));
            if let Some(p) = near.into_iter().find(|p| p.is_file()) {
                return Some(p);
            }
        }
        self.by_name(&path)
    }

    /// The file of the project whose path ends most like `path`: with two
    /// names in common, or the only one of its name for a bare name.
    fn by_name(&mut self, path: &str) -> Option<PathBuf> {
        let parts: Vec<&str> = path.split(['/', '\\']).filter(|p| !p.is_empty()).collect();
        let (last, bare) = (*parts.last()?, parts.len() == 1);
        if self.names.is_none() {
            self.names = Some(names_in(&self.root));
        }
        let all = self.names.as_ref()?.get(last)?;
        let alike = |p: &PathBuf| {
            let names = p.iter().rev().map(|c| c.to_string_lossy());
            names
                .zip(parts.iter().rev())
                .take_while(|(a, b)| a == *b)
                .count()
        };
        let best = all.iter().map(alike).max()?;
        let mut of = all.iter().filter(|p| alike(p) == best);
        let one = of.next()?;
        let sure = of.next().is_none();
        (sure && (bare || best >= 2)).then(|| one.clone())
    }

    /// Whether a file is the project's own.
    pub fn mine(&self, file: &Path) -> bool {
        file.strip_prefix(&self.root).is_ok_and(|rel| {
            !rel.iter()
                .any(|c| c.to_str().is_some_and(|c| OTHERS.contains(&c)))
        })
    }
}

/// The files of a project by their names: so many at the most.
fn names_in(root: &Path) -> HashMap<String, Vec<PathBuf>> {
    let mut out: HashMap<String, Vec<PathBuf>> = HashMap::new();
    let mut dirs = vec![root.to_path_buf()];
    let mut left = 100_000;
    while let Some(dir) = dirs.pop() {
        for e in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
            left -= 1;
            if left == 0 {
                return out;
            }
            let name = e.file_name().to_string_lossy().into_owned();
            // (links are not followed: they can lead in circles)
            match e.file_type() {
                Ok(t) if t.is_dir() => {
                    if !OTHERS.contains(&name.as_str()) {
                        dirs.push(e.path());
                    }
                }
                Ok(t) if t.is_file() => out.entry(name).or_default().push(e.path()),
                _ => {}
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files_are_found() {
        let root = std::env::temp_dir().join(format!("nex-profile-paths-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        for f in [
            "app/src/main.rs",
            "app/src/my file.js",
            "lib/src/main.rs",
            "java/com/ex/One.java",
            "node_modules/x/One.java",
            "app/x/util.c",
            "lib/x/util.c",
        ] {
            let p = root.join(f);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, "").unwrap();
        }
        let mut p = Paths::new(&root.join("app"));
        assert_eq!(
            p.find("app/src/main.rs"),
            Some(root.join("app/src/main.rs"))
        );
        assert_eq!(p.find("src/main.rs"), Some(root.join("app/src/main.rs")));
        assert_eq!(p.find("<string>"), None);
        assert_eq!(p.find("node:fs"), None);
        let url = root.join("app/src/my file.js").display().to_string();
        let url = url.replace('\\', "/").replace(' ', "%20");
        let url = format!(
            "file://{}{url}",
            if url.starts_with('/') { "" } else { "/" }
        );
        assert_eq!(p.find(&url), Some(root.join("app/src/my file.js")));
        let mut p = Paths::new(&root);
        // a package, and a module path of Go
        assert_eq!(
            p.find("com/ex/One.java"),
            Some(root.join("java/com/ex/One.java"))
        );
        assert_eq!(
            p.find("ex.org/m/lib/x/util.c"),
            Some(root.join("lib/x/util.c"))
        );
        // two of them, or only the name of a folder's file in common
        assert_eq!(p.find("util.c"), None);
        assert_eq!(p.find("/build/other/util.c"), None);
        assert!(p.mine(&root.join("lib/x/util.c")));
        assert!(!p.mine(&root.join("node_modules/x/One.java")));
        assert!(!p.mine(Path::new("/usr/lib/x.py")));
        std::fs::remove_dir_all(&root).unwrap();
    }
}
