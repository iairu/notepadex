//! Where the files of a project are, and where its tools run: on this
//! computer, on the server of a remote folder (crate::remote), or in a WSL
//! distro.
//!
//! The editor names a file of a server by its stand-in here
//! (`nex_core::ssh`), and one of a distro by its share (`nex_core::wsl`);
//! the tools there say its real path. What is read from
//! a server comes in as few connections as possible, because each takes a
//! moment.

use crate::remote::sh;
use nex_core::ssh::{quote, Server};
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// Where the project of a remote folder is.
#[derive(Debug, Clone, PartialEq)]
pub struct Remote {
    pub server: Server,
    /// Its folder there.
    pub dir: String,
    /// The files the search saw there, by their paths.
    pub files: Arc<HashSet<String>>,
}

impl Remote {
    /// The path of file `local` (a stand-in) from the project's folder.
    pub fn relative(&self, local: &Path) -> Option<String> {
        let path = nex_core::there::path_on(&self.server, local)?;
        under(&self.dir, &path).map(str::to_string)
    }

    pub fn has(&self, rel: &str) -> bool {
        self.files
            .contains(&crate::sftp::proto::join(&self.dir, rel))
    }
}

/// `path` from folder `dir`, when it is in it.
fn under<'a>(dir: &str, path: &'a str) -> Option<&'a str> {
    let dir = dir.trim_end_matches('/');
    path.strip_prefix(dir)?.strip_prefix('/')
}

/// `path` from folder `dir`, without `.` and `..`.
pub fn absolute(dir: &str, path: &str) -> String {
    let whole = if path.starts_with('/') {
        path.to_string()
    } else {
        format!("{dir}/{path}")
    };
    let mut parts: Vec<&str> = Vec::new();
    for p in whole.split('/') {
        match p {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            p => parts.push(p),
        }
    }
    format!("/{}", parts.join("/"))
}

/// The folders from `dir` up to `/`.
pub fn ancestors(dir: &str) -> Vec<String> {
    let mut out = vec![absolute("/", dir)];
    while out.last().is_some_and(|d| d != "/") {
        let up = crate::sftp::proto::parent(&out[out.len() - 1]);
        out.push(up);
    }
    out
}

// ---- what the tools say about files ---------------------------------------------

/// The project's folder, for reading what its tools say.
pub struct Place {
    dir: PathBuf,
    there: Option<There>,
}

struct There {
    server: Server,
    dir: String,
    /// `dir` with its links followed, as many tools say it.
    real: String,
    texts: RefCell<HashMap<String, Option<Arc<str>>>>,
    found: RefCell<HashMap<String, Option<String>>>,
}

impl Place {
    pub fn local(dir: &Path) -> Place {
        Place {
            dir: dir.to_path_buf(),
            there: None,
        }
    }

    pub fn remote(dir: &Path, remote: &Remote, real: &str) -> Place {
        Place {
            dir: dir.to_path_buf(),
            there: Some(There {
                server: remote.server.clone(),
                dir: remote.dir.clone(),
                real: real.to_string(),
                texts: Default::default(),
                found: Default::default(),
            }),
        }
    }

    /// The project's folder, as the editor names it.
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// `path`, as a tool said it, from the project's folder, with `/`.
    pub fn relative(&self, path: &str) -> String {
        if let Some(t) = &self.there {
            return under(&t.dir, path)
                .or_else(|| under(&t.real, path))
                .unwrap_or(path)
                .to_string();
        }
        let p = Path::new(path);
        let real = nex_core::fs::canonicalize(&self.dir).ok();
        p.strip_prefix(&self.dir)
            .ok()
            .or_else(|| real.as_ref().and_then(|r| p.strip_prefix(r).ok()))
            // Vitest writes C:/x for C:\x
            .map(super::model::slashes)
            .or_else(|| {
                let d = self.dir.to_string_lossy().replace('\\', "/");
                Some(path.strip_prefix(&d)?.trim_start_matches('/').to_string())
            })
            .unwrap_or_else(|| path.replace('\\', "/"))
    }

    /// The file a tool calls `path`, as the editor names it. Tools follow
    /// links (/tmp is /private/tmp on macOS); the editor has the path as
    /// it was opened.
    pub fn file(&self, path: &str) -> PathBuf {
        if let Some(t) = &self.there {
            let rel = under(&t.real, path).unwrap_or(path);
            return nex_core::ssh::local_of(&t.server, &absolute(&t.dir, rel));
        }
        let at = self.dir.join(path);
        if at.starts_with(&self.dir) {
            return at;
        }
        let real = nex_core::fs::canonicalize(&self.dir).ok();
        match real.and_then(|r| at.strip_prefix(r).ok().map(Path::to_path_buf)) {
            Some(rel) => self.dir.join(rel),
            None => at,
        }
    }

    /// The file `path` in the project's folder or one above it: tools of a
    /// workspace name files from its top.
    pub fn file_above(&self, path: &str) -> Option<PathBuf> {
        let Some(t) = &self.there else {
            return self
                .dir
                .ancestors()
                .map(|d| d.join(path))
                .find(|f| f.is_file());
        };
        let found = t.found.borrow().get(path).cloned();
        let found = found.unwrap_or_else(|| {
            let mut places: Vec<String> = ancestors(&t.dir)
                .iter()
                .map(|d| absolute(d, path))
                .collect();
            places.dedup();
            let list: Vec<String> = places.iter().map(|p| quote(p)).collect();
            // its text with it: that is asked for next
            let out = nex_core::ssh::run(
                &t.server,
                &sh(&format!(
                    "for f in {}; do if [ -f \"$f\" ]; then printf '%s\\n' \"$f\"; exec cat -- \"$f\"; fi; done; exit 1",
                    list.join(" ")
                )),
            );
            let found = out.ok().and_then(|o| {
                let (file, text) = o.split_once('\n')?;
                t.texts
                    .borrow_mut()
                    .insert(file.to_string(), Some(text.into()));
                Some(file.to_string())
            });
            t.found.borrow_mut().insert(path.to_string(), found.clone());
            found
        })?;
        Some(nex_core::ssh::local_of(&t.server, &found))
    }

    /// The text of a file [`Place::file`] gave.
    pub fn text(&self, file: &Path) -> Option<Arc<str>> {
        let Some(t) = &self.there else {
            return std::fs::read_to_string(file).ok().map(Into::into);
        };
        let server = &t.server;
        let path = nex_core::there::path_on(server, file)?;
        if let Some(known) = t.texts.borrow().get(&path) {
            return known.clone();
        }
        let text: Option<Arc<str>> =
            nex_core::ssh::run(server, &format!("cat -- {}", quote(&path)))
                .ok()
                .map(Into::into);
        t.texts.borrow_mut().insert(path, text.clone());
        text
    }

    /// Reads many files at once, for [`Place::text`].
    pub fn read_ahead<'a>(&self, files: impl Iterator<Item = &'a PathBuf>) -> Result<(), String> {
        let Some(t) = &self.there else {
            return Ok(());
        };
        let names: Vec<String> = files
            .filter_map(|f| nex_core::there::path_on(&t.server, f))
            .filter(|p| !t.texts.borrow().contains_key(p))
            .collect();
        let mut found = fetch(&t.server, &names, &[])?;
        let mut texts = t.texts.borrow_mut();
        for n in names {
            let text = found.remove(&n);
            texts.insert(n, text.map(Into::into));
        }
        Ok(())
    }
}

// ---- reading a server --------------------------------------------------------------

/// The files `whole`, and those of `narrowed` that may hold a test, with
/// their text, by path.
fn fetch(
    server: &Server,
    whole: &[String],
    narrowed: &[String],
) -> Result<HashMap<String, String>, String> {
    let mut out = HashMap::new();
    if whole.is_empty() && narrowed.is_empty() {
        return Ok(out);
    }
    crate::remote::need_tar(server)?;
    let mut input = String::new();
    for (sign, names) in [('W', whole), ('N', narrowed)] {
        for n in names {
            // names from `/`: tar takes the leading one off anyway
            input.push_str(&format!("{sign}.{n}\n"));
        }
    }
    let archive = nex_core::ssh::run_bytes(
        server,
        &sh(
            "t=$(mktemp) || exit 1; trap 'rm -f \"$t\"' EXIT; cat > \"$t\"; cd / || exit 1; \
         { sed -n 's/^W//p' \"$t\"; sed -n 's/^N//p' \"$t\" | tr '\\n' '\\000' | \
         xargs -0 grep -l -F -e test -e Test -e TEST -e 'it(' -e 'it ' -e Fact -e Theory -e SCENARIO -- /dev/null 2>/dev/null; } | \
         tar -cf - -T - 2>/dev/null; true",
        ),
        Some(input.as_bytes()),
    )
    .map_err(|e| format!("{server}: {e}"))?;
    let mut a = tar::Archive::new(&archive[..]);
    for entry in a.entries().map_err(|e| format!("{server}: {e}"))? {
        use std::io::Read;
        let Ok(mut entry) = entry else { break };
        if !entry.header().entry_type().is_file() {
            continue;
        }
        let name = String::from_utf8_lossy(&entry.path_bytes()).into_owned();
        let mut text = String::new();
        if entry.read_to_string(&mut text).is_ok() {
            out.insert(absolute("/", &name), text);
        }
    }
    Ok(out)
}

/// The files of a folder on a server that a search for tests looks at.
pub struct Listing {
    pub server: Server,
    pub files: Arc<HashSet<String>>,
    pub texts: HashMap<String, String>,
}

/// The files that say what a folder is, or that it uses a tool.
const MARKERS: &[&str] = &[
    "Cargo.toml",
    "go.mod",
    "package.json",
    "pytest.ini",
    "pyproject.toml",
    "tox.ini",
    "setup.cfg",
    "setup.py",
    "vitest.config.*",
    "jest.config.*",
    "pom.xml",
    "mvnw",
    "build.gradle",
    "build.gradle.kts",
    "gradlew",
    "*.csproj",
    "CMakeLists.txt",
    "composer.json",
    "phpunit.xml",
    "phpunit.xml.dist",
    "Gemfile",
    "Rakefile",
    ".rspec",
    "*.gemspec",
];

const SOURCES: &[&str] = &[
    "*.rs",
    "*.py",
    "*.go",
    "*.[cm][jt]s",
    "*.[jt]s",
    "*.[jt]sx",
    "*.java",
    "*.cs",
    "*.cpp",
    "*.cc",
    "*.cxx",
    "*.c++",
    "*.php",
    "*.rb",
];

/// The marker files that are read.
const READ: &[&str] = &[
    "Cargo.toml",
    "go.mod",
    "package.json",
    "pom.xml",
    "build.gradle",
    "build.gradle.kts",
    "composer.json",
    "Gemfile",
];

/// The command that lists them: the paths of all files under `root` with
/// such names, and of the marker files in the folders above it.
fn list_script(root: &str) -> String {
    let names = |list: &[&str]| {
        list.iter()
            .map(|n| format!("-name {}", quote(n)))
            .collect::<Vec<_>>()
            .join(" -o ")
    };
    let above: Vec<String> = ancestors(root)
        .iter()
        .skip(1)
        .map(|d| quote(if d == "/" { "" } else { d }))
        .collect();
    let markers: Vec<String> = MARKERS.iter().map(|m| format!("\"$d\"/{m}")).collect();
    format!(
        "cd -- {root} || exit 1; for d in {}; do for f in {}; do [ -f \"$f\" ] && printf '%s\\n' \"$f\"; done; done; \
         find {root} -mindepth 1 \\( -type d \\( -name '.*' -o {} \\) -prune \\) -o \
         \\( {} -o {} \\) -type f -size -4000001c -print 2>/dev/null | head -n {}; true",
        above.join(" "),
        markers.join(" "),
        names(super::model::SKIPPED),
        names(MARKERS),
        names(SOURCES),
        super::model::MAX_FILES,
        root = quote(root),
    )
}

/// Lists and reads what a search for tests in `root` needs.
pub fn list(server: &Server, root: &str) -> Result<Listing, String> {
    let root = absolute("/", root);
    let out = nex_core::ssh::run(server, &sh(&list_script(&root)))
        .map_err(|e| format!("{server}: {e}"))?;
    let files: HashSet<String> = out
        .lines()
        .filter(|l| l.starts_with('/'))
        .map(|l| absolute("/", l))
        .collect();
    let (mut whole, mut narrowed) = (Vec::new(), Vec::new());
    for f in &files {
        let name = f.rsplit('/').next().unwrap_or("");
        if READ.contains(&name) {
            whole.push(f.clone());
        } else if super::model::candidate(Path::new(f)) {
            narrowed.push(f.clone());
        }
    }
    whole.sort();
    narrowed.sort();
    let texts = fetch(server, &whole, &narrowed)?;
    Ok(Listing {
        server: server.clone(),
        files: Arc::new(files),
        texts,
    })
}

/// The text of files on a server, by path.
pub fn texts(server: &Server, files: &[String]) -> Result<HashMap<String, String>, String> {
    fetch(server, files, &[])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn place() -> (Server, Place) {
        let server = Server::parse("me@host").unwrap();
        let remote = Remote {
            server: server.clone(),
            dir: "/srv/my app".into(),
            files: Default::default(),
        };
        let dir = nex_core::ssh::local_of(&server, &remote.dir);
        let place = Place::remote(&dir, &remote, "/data/my app");
        (server, place)
    }

    #[test]
    fn paths_of_a_server() {
        let (server, p) = place();
        assert_eq!(p.relative("/srv/my app/a/b.py"), "a/b.py");
        assert_eq!(p.relative("/data/my app/a/b.py"), "a/b.py");
        assert_eq!(p.relative("/srv/my apple/b.py"), "/srv/my apple/b.py");
        let at = |s: &str| nex_core::ssh::local_of(&server, s);
        assert_eq!(p.file("./src/../a.go"), at("/srv/my app/a.go"));
        assert_eq!(p.file("/data/my app/a.go"), at("/srv/my app/a.go"));
        assert_eq!(p.file("/usr/lib/x.rs"), at("/usr/lib/x.rs"));
        let r = Remote {
            server: server.clone(),
            dir: "/srv/my app".into(),
            files: Arc::new(["/srv/my app/tests/api/main.rs".to_string()].into()),
        };
        assert_eq!(
            r.relative(&at("/srv/my app/a:b/t.py")).as_deref(),
            Some("a:b/t.py")
        );
        assert_eq!(r.relative(&at("/srv/other")), None);
        assert!(r.has("tests/api/main.rs") && !r.has("tests/x/main.rs"));
    }

    #[test]
    fn folders_above() {
        assert_eq!(ancestors("/a/b"), ["/a/b", "/a", "/"]);
        assert_eq!(ancestors("/"), ["/"]);
        let s = list_script("/srv/it's");
        assert!(
            s.starts_with(r"cd -- '/srv/it'\''s' || exit 1; for d in /srv ''; do"),
            "{s}"
        );
    }
}
