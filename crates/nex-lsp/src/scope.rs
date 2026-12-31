//! What a language server is given to look at: the folder the user opened
//! (Folder as Workspace), or single files when none is open.
//!
//! - No folder holds the file: the server gets no folder at all, as in
//!   VS Code, and looks at the documents it is sent one by one. It never
//!   searches the folder the file happens to be in, which may be a home
//!   folder or a whole disk.
//! - A folder holds it: the server gets that folder, or the project of the
//!   file inside it, but never a folder above the opened one.

use crate::config::{Launch, Resolved};
use crate::servers;
use serde_json::{json, Map, Value};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::Duration;
use web_time::Instant;

/// Where a server runs for a file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Scope {
    /// The project, or for `single` only the folder the process runs in.
    pub root: PathBuf,
    /// No folder is open: the server is given files, not a folder.
    pub single: bool,
}

/// `path` without Windows' `\\?\`, so that paths compare.
pub(crate) fn plain(path: &Path) -> PathBuf {
    if !cfg!(windows) {
        return path.to_path_buf();
    }
    let s = path.to_string_lossy();
    if let Some(share) = s.strip_prefix(r"\\?\UNC\") {
        return PathBuf::from(format!(r"\\{share}"));
    }
    PathBuf::from(s.strip_prefix(r"\\?\").unwrap_or(&s))
}

/// The folders the user opened, as given and with links resolved
/// (documents are opened by their resolved path).
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(crate) struct Folders(Vec<PathBuf>);

impl Folders {
    pub fn new(folders: &[PathBuf]) -> Folders {
        let mut all = Vec::new();
        for f in folders {
            // a server's folder is not on this disk: asking would wait
            let real = match nex_core::ssh::locate(f) {
                Some(_) => None,
                None => nex_core::fs::canonicalize(f).ok(),
            };
            for p in std::iter::once(f.clone()).chain(real) {
                let p = plain(&nex_core::wsl::normalize(&p));
                if !all.contains(&p) {
                    all.push(p);
                }
            }
        }
        Folders(all)
    }

    /// The opened folder that holds `file`, spelled as in `file`; the
    /// outermost one, so folders opened inside each other share servers.
    pub fn holding(&self, file: &Path) -> Option<PathBuf> {
        file.ancestors()
            .skip(1)
            .filter(|a| self.0.contains(&plain(a)))
            .last()
            .map(Path::to_path_buf)
    }
}

/// Whether `dir` has the root marker `m`: a name, or `*.ext`.
pub(crate) fn has_marker(dir: &Path, m: &str) -> bool {
    match m.strip_prefix("*.") {
        Some(ext) => std::fs::read_dir(dir).is_ok_and(|rd| {
            rd.flatten().any(|e| {
                Path::new(&e.file_name())
                    .extension()
                    .is_some_and(|x| x.eq_ignore_ascii_case(ext))
            })
        }),
        None => dir.join(m).exists(),
    }
}

/// The root of server `id` for `file` in the opened `folder`: the
/// outermost folder with a root marker, so that the packages of one
/// repository share a server; else `folder` itself, or `None` when
/// `strict` (servers that only make sense in a configured project).
pub(crate) fn root_in(
    folder: &Path,
    file: &Path,
    id: &str,
    markers: &[String],
    strict: bool,
) -> Option<PathBuf> {
    // rust-analyzer is told which Cargo projects to load
    if id == RUST {
        return Some(folder.to_path_buf());
    }
    // outermost first
    let mut dirs: Vec<&Path> = file
        .ancestors()
        .skip(1)
        .take_while(|d| d.starts_with(folder))
        .collect();
    dirs.reverse();
    let found = if servers::finds_projects(id) {
        dirs.iter()
            .find(|d| markers.iter().any(|m| has_marker(d, m)))
    } else {
        markers
            .iter()
            .find_map(|m| dirs.iter().find(|d| has_marker(d, m)))
    };
    match found {
        Some(d) => Some(d.to_path_buf()),
        None if strict => None,
        None => Some(folder.to_path_buf()),
    }
}

/// An empty folder for the servers of single files to run in: some search
/// the folder they run in when they are given none.
pub(crate) fn empty_dir(install_dir: Option<&Path>) -> Option<PathBuf> {
    let dir = match install_dir {
        Some(d) => d.join("data").join("single-files"),
        None => std::env::temp_dir().join("notepadex-single-files"),
    };
    std::fs::create_dir_all(&dir).ok()?;
    Some(dir)
}

/// Whether `path` is source code of a library or toolchain, which one
/// gets to by following a definition: it goes to the server that is
/// running rather than getting one of its own.
pub(crate) fn is_library(path: &Path) -> bool {
    let names: Vec<_> = path
        .components()
        .map(|c| c.as_os_str().to_string_lossy())
        .collect();
    let has = |n: &str| names.iter().any(|x| x == n);
    let pair = |a: &str, b: &str| names.windows(2).any(|w| w[0] == a && w[1] == b);
    ["rustlib", "site-packages", "dist-packages", "node_modules"]
        .iter()
        .any(|n| has(n))
        || ["typeshed", "typeshed-fallback"].iter().any(|n| has(n))
        || (has(".cargo") && has("registry"))
        || (has(".cargo") && pair("git", "checkouts"))
        || pair("pkg", "mod")
}

// ----- rust-analyzer --------------------------------------------------------

pub(crate) const RUST: &str = "rust-analyzer";

/// What rust-analyzer is to load for a file.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum RustProject {
    /// The `Cargo.toml` (or `rust-project.json`) of its workspace.
    Manifest(PathBuf),
    /// The file on its own.
    Detached(PathBuf),
}

/// The project of `file` in the opened `folder`. Only projects with an
/// open file are loaded: a folder of many projects would take minutes and
/// gigabytes otherwise.
pub(crate) fn rust_project(folder: Option<&Path>, file: &Path) -> RustProject {
    let Some(folder) = folder else {
        return RustProject::Detached(file.to_path_buf());
    };
    let dirs: Vec<&Path> = file
        .ancestors()
        .skip(1)
        .take_while(|d| d.starts_with(folder))
        .collect();
    let Some(at) = dirs.iter().position(|d| d.join("Cargo.toml").is_file()) else {
        let json = dirs.iter().map(|d| d.join("rust-project.json"));
        return match json.into_iter().find(|p| p.is_file()) {
            Some(p) => RustProject::Manifest(p),
            None => RustProject::Detached(file.to_path_buf()),
        };
    };
    let package = dirs[at];
    let workspace = dirs[at..]
        .iter()
        .find(|d| is_workspace_of(d, package))
        .unwrap_or(&dirs[at]);
    RustProject::Manifest(workspace.join("Cargo.toml"))
}

/// Whether `dir` has a Cargo workspace that does not exclude `package`.
fn is_workspace_of(dir: &Path, package: &Path) -> bool {
    let Ok(text) = std::fs::read_to_string(dir.join("Cargo.toml")) else {
        return false;
    };
    let Ok(manifest) = text.parse::<toml::Table>() else {
        return false;
    };
    let Some(workspace) = manifest.get("workspace") else {
        return false;
    };
    let excluded = workspace.get("exclude").and_then(|e| e.as_array());
    !excluded
        .into_iter()
        .flatten()
        .filter_map(|e| e.as_str())
        .any(|e| package.starts_with(dir.join(e)))
}

/// Rust errors about other files, which a file on its own always has.
const OTHER_FILES: &[&str] = &[
    "E0432",
    "E0583",
    "macro-error",
    "unlinked-file",
    "unresolved-extern-crate",
    "unresolved-import",
    "unresolved-macro-call",
    "unresolved-module",
];

/// What rust-analyzer was told to load; more is added as files are opened.
#[derive(Debug)]
pub(crate) struct RustLoad {
    /// The user's own settings, without the `rust-analyzer` around them.
    base: Value,
    single: bool,
    /// Manifests and files, each also as the server spells it.
    linked: Vec<(PathBuf, String)>,
    detached: Vec<(PathBuf, String)>,
    /// Links and folders in the projects that lead round in circles.
    endless: Vec<PathBuf>,
    /// All folders it must not read.
    exclude: Vec<String>,
}

impl RustLoad {
    pub fn new(r: &Resolved, single: bool) -> RustLoad {
        let mut base = Map::new();
        let settings = r.settings.as_ref().and_then(|s| s.get(RUST));
        for v in [r.initialization_options.as_ref(), settings] {
            if let Some(Value::Object(o)) = v {
                base.extend(o.clone());
            }
        }
        RustLoad {
            base: Value::Object(base),
            single,
            linked: Vec::new(),
            detached: Vec::new(),
            endless: Vec::new(),
            exclude: Vec::new(),
        }
    }

    /// The user's own settings.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn base(&self) -> &Value {
        &self.base
    }

    /// Adds `project`; whether that changed anything. `to` spells a path
    /// for the server; `local` when its files are on this machine's disk.
    pub fn add(
        &mut self,
        project: RustProject,
        to: &dyn Fn(&Path) -> Option<String>,
        local: bool,
    ) -> bool {
        // the user said what to load
        if self.base.get("linkedProjects").is_some() {
            return false;
        }
        let manifest = matches!(project, RustProject::Manifest(_));
        let (list, path) = match project {
            RustProject::Manifest(p) => (&mut self.linked, p),
            RustProject::Detached(p) => (&mut self.detached, p),
        };
        let Some(text) = to(&path).filter(|t| list.iter().all(|(_, l)| l != t)) else {
            return false;
        };
        if let (true, true, Some(dir)) = (manifest, local, path.parent()) {
            self.endless.extend(endless(dir));
        }
        list.push((path, text));
        let beside = self.beside_files();
        self.exclude = self
            .endless
            .iter()
            .chain(&beside)
            .filter_map(|p| to(p))
            .collect();
        true
    }

    /// The folders beside the files that are on their own, but for those
    /// something is loaded from: rust-analyzer would read all of the
    /// folder such a file is in, a home folder or a whole disk perhaps.
    fn beside_files(&self) -> Vec<PathBuf> {
        let parents = |l: &[(PathBuf, String)]| -> Vec<PathBuf> {
            l.iter()
                .filter_map(|(p, _)| p.parent().map(Path::to_path_buf))
                .collect()
        };
        let projects = parents(&self.linked);
        let mut stack = parents(&self.detached);
        let files = stack.clone();
        let mut done = HashSet::new();
        let mut out = Vec::new();
        while let Some(dir) = stack.pop() {
            if projects.iter().any(|p| dir.starts_with(p)) || !done.insert(dir.clone()) {
                continue;
            }
            let Ok(read) = std::fs::read_dir(&dir) else {
                continue;
            };
            for e in read.flatten() {
                let Ok(kind) = e.file_type() else { continue };
                let path = dir.join(e.file_name());
                if !kind.is_dir() && !(kind.is_symlink() && path.is_dir()) {
                    continue;
                }
                if files.iter().chain(&projects).any(|p| p.starts_with(&path)) {
                    stack.push(path);
                } else if out.len() < MAX_BESIDE {
                    out.push(path);
                }
            }
        }
        out.sort();
        out
    }

    fn options(&self) -> Value {
        let mut v = self.base.clone();
        if self.base.get("linkedProjects").is_some() {
            return v;
        }
        let extend = |list: &mut Value, more: Vec<Value>| {
            let mut all = list.as_array().cloned().unwrap_or_default();
            all.extend(more);
            *list = Value::Array(all);
        };
        let spelled =
            |l: &[(PathBuf, String)]| -> Value { l.iter().map(|(_, t)| json!(t)).collect() };
        v["linkedProjects"] = spelled(&self.linked);
        v["detachedFiles"] = spelled(&self.detached);
        if self.linked.is_empty() && v.get("checkOnSave").is_none() {
            // there is nothing `cargo check` could check
            v["checkOnSave"] = json!(false);
        }
        if !self.exclude.is_empty() && matches!(v.get("files"), None | Some(Value::Object(_))) {
            let more = self.exclude.iter().map(|e| json!(e)).collect();
            extend(&mut v["files"]["exclude"], more);
        }
        if self.single && matches!(v.get("diagnostics"), None | Some(Value::Object(_))) {
            let more = OTHER_FILES.iter().map(|e| json!(e)).collect();
            extend(&mut v["diagnostics"]["disabled"], more);
        }
        v
    }

    pub fn settings(&self) -> Value {
        json!({ RUST: self.options() })
    }

    /// Has `r` start with it.
    pub fn apply(&self, r: &mut Resolved) {
        r.initialization_options = Some(self.options());
        r.settings = Some(self.settings());
    }
}

/// Changes how server `r` starts when it is given single files.
pub(crate) fn for_single_files(r: &mut Resolved) {
    // clangd finds the compile commands above a file, which helps, and
    // would index all they name, which is a project nobody opened
    if r.id == "clangd" {
        if let Launch::Process { args, .. } = &mut r.launch {
            if !args.iter().any(|a| a.starts_with("--background-index")) {
                args.push("--background-index=false".into());
            }
        }
    }
}

// ----- links that go round in circles -----------------------------------------

/// The most entries, links and time spent on looking for them.
const MAX_ENTRIES: usize = 200_000;
const MAX_LINKS: usize = 1000;
/// The most folders beside single files that are listed.
const MAX_BESIDE: usize = 10_000;
const MAX_TIME: Duration = Duration::from_millis(1500);

struct Link {
    /// Where it was found, through the links on the way.
    seen: PathBuf,
    /// The same with links resolved.
    real: PathBuf,
    target: PathBuf,
}

/// The folder links below `root` that lead back to where they are, by
/// themselves or through each other, and the `node_modules` folders, whose
/// packages link to each other. rust-analyzer follows links: a handful
/// of folders linked with each other keeps it busy for ever. Links that
/// only share a folder are not listed: code can need them.
pub(crate) fn endless(root: &Path) -> Vec<PathBuf> {
    let start = Instant::now();
    let Ok(real) = std::fs::canonicalize(root) else {
        return Vec::new();
    };
    let mut skip = Vec::new();
    let mut links: Vec<Link> = Vec::new();
    // real folders walked: each once, however many links lead there
    let mut walked = HashSet::from([real.clone()]);
    let mut stack = vec![(root.to_path_buf(), real)];
    let mut entries = 0;
    'walk: while let Some((seen, real)) = stack.pop() {
        let Ok(read) = std::fs::read_dir(&real) else {
            continue;
        };
        for e in read.flatten() {
            entries += 1;
            if entries > MAX_ENTRIES || links.len() >= MAX_LINKS || start.elapsed() > MAX_TIME {
                break 'walk;
            }
            let Ok(kind) = e.file_type() else { continue };
            // (a junction of Windows counts as a link too)
            if !kind.is_dir() && !kind.is_symlink() {
                continue;
            }
            let name = e.file_name();
            let (seen, real) = (seen.join(&name), real.join(&name));
            if name == "node_modules" {
                skip.push(seen);
                continue;
            }
            if name == ".git" || name == "target" {
                continue;
            }
            if kind.is_dir() {
                if walked.insert(real.clone()) {
                    stack.push((seen, real));
                }
                continue;
            }
            let Ok(target) = std::fs::canonicalize(&real) else {
                continue;
            };
            if !target.is_dir() {
                continue;
            }
            // not into a folder around this one: that is a circle already
            if !real.starts_with(&target) && walked.insert(target.clone()) {
                stack.push((seen.clone(), target.clone()));
            }
            links.push(Link { seen, real, target });
        }
    }
    // a link leads to the links below its target; those that lead nowhere,
    // or that no link leads to, are in no circle
    let next: Vec<Vec<usize>> = links
        .iter()
        .map(|l| {
            (0..links.len())
                .filter(|i| links[*i].real.starts_with(&l.target))
                .collect()
        })
        .collect();
    let mut circle = vec![true; links.len()];
    loop {
        let mut reached = vec![false; links.len()];
        for (n, _) in next.iter().zip(&circle).filter(|(_, c)| **c) {
            for j in n {
                reached[*j] = true;
            }
        }
        let mut changed = false;
        for i in 0..links.len() {
            if circle[i] && !(reached[i] && next[i].iter().any(|j| circle[*j])) {
                circle[i] = false;
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }
    let round = links.into_iter().zip(circle).filter(|(_, c)| *c);
    skip.extend(round.map(|(l, _)| l.seen));
    skip.sort();
    skip
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("nex-scope-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn file(path: PathBuf, text: &str) -> PathBuf {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, text).unwrap();
        path
    }

    fn markers(m: &[&str]) -> Vec<String> {
        m.iter().map(|m| m.to_string()).collect()
    }

    #[test]
    fn roots_stay_in_the_opened_folder() {
        let dir = temp("roots");
        file(dir.join("pyproject.toml"), "");
        let folder = dir.join("open");
        let a = file(folder.join("a/pyproject.toml"), "");
        file(folder.join("a/lib/pyproject.toml"), "");
        let m = markers(&["pyproject.toml", ".git"]);
        // the outermost project, never the one above the opened folder
        let root = |f: PathBuf| root_in(&folder, &f, "pyright", &m, false);
        assert_eq!(
            root(folder.join("a/lib/x.py")).as_deref(),
            a.parent(),
            "outermost"
        );
        assert_eq!(root(folder.join("b/x.py")), Some(folder.clone()));
        assert_eq!(
            root_in(&folder, &folder.join("x.js"), "eslint", &m, true),
            None
        );

        let folders = Folders::new(&[folder.join("a"), folder.clone()]);
        assert_eq!(folders.holding(&folder.join("a/x.py")), Some(folder));
        assert_eq!(folders.holding(&dir.join("x.py")), None);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn cargo_projects() {
        let dir = temp("cargo");
        let top = file(
            dir.join("Cargo.toml"),
            "[workspace]\nmembers = [\"crates/*\"]\nexclude = [\"tools\"]\n",
        );
        file(dir.join("crates/a/Cargo.toml"), "[package]\nname = \"a\"\n");
        let tool = file(dir.join("tools/t/Cargo.toml"), "[package]\nname = \"t\"\n");
        let of = |folder: &Path, f: &str| rust_project(Some(folder), &dir.join(f));
        let member = "crates/a/src/lib.rs";
        assert_eq!(of(&dir, member), RustProject::Manifest(top));
        assert_eq!(of(&dir, "tools/t/src/main.rs"), RustProject::Manifest(tool));
        // only a member is open: cargo finds its workspace itself
        assert_eq!(
            of(&dir.join("crates/a"), member),
            RustProject::Manifest(dir.join("crates/a/Cargo.toml"))
        );
        assert_eq!(
            rust_project(None, &dir.join(member)),
            RustProject::Detached(dir.join(member))
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn folders_beside_single_files_are_not_read() {
        let dir = temp("beside");
        for d in ["photos/2026", "p/src/deep", "p/docs", "one/src"] {
            std::fs::create_dir_all(dir.join(d)).unwrap();
        }
        let r = Resolved {
            id: RUST.into(),
            launch: Launch::BuiltIn,
            root_markers: Vec::new(),
            initialization_options: None,
            settings: Some(json!({RUST: {"files": {"exclude": ["mine"]}}})),
            addon: false,
            requires_marker: false,
            env: Vec::new(),
            found: None,
        };
        let to = |p: &Path| Some(p.to_string_lossy().into_owned());
        let excluded = |l: &RustLoad| l.settings()[RUST]["files"]["exclude"].clone();
        // with the separators of this system throughout
        let at = |p: &str| dir.join(p).components().collect::<PathBuf>();
        let path = |p: &str| to(&at(p)).unwrap();
        let mut load = RustLoad::new(&r, true);
        let file = RustProject::Detached(dir.join("a.rs"));
        assert!(load.add(file, &to, true));
        assert_eq!(
            excluded(&load),
            json!(["mine", path("one"), path("p"), path("photos")])
        );
        // a file further down, and a project
        let file = |p: &str| RustProject::Detached(at(p));
        assert!(load.add(file("p/src/b.rs"), &to, true));
        assert!(!load.add(file("p/src/b.rs"), &to, true), "known");
        let one = RustProject::Manifest(dir.join("one/Cargo.toml"));
        assert!(load.add(one, &to, true));
        assert_eq!(
            excluded(&load),
            json!(["mine", path("p/docs"), path("p/src/deep"), path("photos")])
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn library_files() {
        for p in [
            "/r/lib/rustlib/src/rust/library/core/src/lib.rs",
            "/home/me/.cargo/registry/src/x/serde/src/lib.rs",
            "/v/lib/python3/site-packages/x.py",
            "/go/pkg/mod/x/y.go",
        ] {
            assert!(is_library(Path::new(p)), "{p}");
        }
        assert!(!is_library(Path::new("/home/me/registry/src/mod/a.rs")));
    }

    #[cfg(unix)]
    #[test]
    #[cfg_attr(miri, ignore = "the search ends after a time that is too short there")]
    fn links_in_circles() {
        use std::os::unix::fs::symlink;
        let dir = temp("links");
        // eight folders, each linking to all others
        for i in 0..8 {
            std::fs::create_dir_all(dir.join(format!("d{i}/sub"))).unwrap();
        }
        for i in 0..8 {
            for j in (0..8).filter(|j| *j != i) {
                symlink(dir.join(format!("d{j}")), dir.join(format!("d{i}/l{j}"))).unwrap();
            }
        }
        symlink(&dir, dir.join("self")).unwrap();
        symlink(dir.parent().unwrap(), dir.join("up")).unwrap();
        // shared code and broken links are no circles
        std::fs::create_dir_all(dir.join("common/src")).unwrap();
        std::fs::create_dir_all(dir.join("app")).unwrap();
        symlink(dir.join("common/src"), dir.join("app/common")).unwrap();
        symlink(dir.join("gone"), dir.join("app/broken")).unwrap();
        std::fs::create_dir_all(dir.join("app/node_modules/x")).unwrap();

        let start = Instant::now();
        let found = endless(&dir);
        assert!(start.elapsed() < Duration::from_secs(5));
        assert_eq!(found.len(), 8 * 7 + 3, "{found:?}");
        assert!(found.contains(&dir.join("self")));
        assert!(found.contains(&dir.join("up")));
        assert!(found.contains(&dir.join("app/node_modules")));
        assert!(!found.contains(&dir.join("app/common")));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    #[cfg_attr(miri, ignore = "the search ends after a time that is too short there")]
    fn many_folders_take_no_time() {
        let dir = temp("many");
        for i in 0..3000 {
            std::fs::create_dir_all(dir.join(format!("{}/{i}", i % 50))).unwrap();
        }
        let start = Instant::now();
        assert!(endless(&dir).is_empty());
        assert!(start.elapsed() < Duration::from_secs(5));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
