//! Which tests a saved file can change the result of ("Run Affected Tests
//! on Save"): those in the file, and those in the files that use it, also
//! by way of others.
//!
//! What a file uses is read from its text: what it imports or includes,
//! or, where a language imports little by file (Java, C#, PHP, Ruby), the
//! types it names. A name that stands for two things counts as both:
//! rather a test too many than one too few.

use super::model::{self, CaseId, Framework, Project};
use super::state::Selection;
use fancy_regex::Regex;
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::SystemTime;

/// The languages whose files can use each other.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Family {
    Rust,
    Python,
    Go,
    JavaScript,
    Java,
    CSharp,
    Cpp,
    Php,
    Ruby,
}

fn family(path: &Path) -> Option<Family> {
    Some(match path.extension()?.to_str()? {
        "rs" => Family::Rust,
        "py" => Family::Python,
        "go" => Family::Go,
        "js" | "jsx" | "mjs" | "cjs" | "ts" | "mts" | "cts" | "tsx" | "vue" | "svelte" => {
            Family::JavaScript
        }
        "java" | "kt" | "groovy" | "scala" => Family::Java,
        "cs" => Family::CSharp,
        "c" | "cc" | "cpp" | "cxx" | "c++" | "h" | "hh" | "hpp" | "hxx" | "inl" | "ipp" => {
            Family::Cpp
        }
        "php" => Family::Php,
        "rb" => Family::Ruby,
        _ => return None,
    })
}

fn family_of(framework: Framework) -> Family {
    match framework {
        Framework::Cargo => Family::Rust,
        Framework::Pytest => Family::Python,
        Framework::Go => Family::Go,
        Framework::Jest | Framework::Vitest => Family::JavaScript,
        Framework::Maven | Framework::Gradle => Family::Java,
        Framework::Dotnet => Family::CSharp,
        Framework::CMake => Family::Cpp,
        Framework::PhpUnit | Framework::Pest => Family::Php,
        Framework::RSpec | Framework::Minitest => Family::Ruby,
    }
}

/// Whether saving a file can change the result of a test.
pub fn matters(path: &Path) -> bool {
    family(path).is_some()
}

/// What a file is called by others, and what it calls.
#[derive(Debug, Clone, Default, PartialEq)]
struct Links {
    provides: Vec<String>,
    uses: HashSet<String>,
}

/// What was read of files, kept from one save to the next.
#[derive(Default)]
pub struct Index {
    here: HashMap<PathBuf, (SystemTime, u64, Arc<Links>)>,
    /// Of servers: read once, then only what is saved from here.
    there: HashMap<PathBuf, Arc<Links>>,
}

/// More files than this on a server are not read: only the tests in the
/// saved file run then.
const MAX_THERE: usize = 5_000;

/// The files above that say what a source file is a part of.
#[derive(Default)]
struct Above {
    /// By folder: the nearest Cargo.toml's folder and crate, go.mod's
    /// and module, or package.json's and package.
    known: HashMap<PathBuf, Option<(PathBuf, String)>>,
}

impl Above {
    fn of(&mut self, dir: &Path, family: Family) -> Option<(PathBuf, String)> {
        if let Some(k) = self.known.get(dir) {
            return k.clone();
        }
        let own = match family {
            Family::Rust => std::fs::read_to_string(dir.join("Cargo.toml"))
                .ok()
                .and_then(|t| crate::tasks::cargo_package(&t))
                .map(|n| n.replace('-', "_")),
            Family::Go => std::fs::read_to_string(dir.join("go.mod"))
                .ok()
                .and_then(|t| {
                    let line = t.lines().find_map(|l| l.trim().strip_prefix("module "))?;
                    Some(line.trim().trim_matches('"').to_string())
                }),
            Family::JavaScript => std::fs::read_to_string(dir.join("package.json"))
                .ok()
                .map(|t| {
                    let v = serde_json::from_str::<serde_json::Value>(&t).unwrap_or_default();
                    v["name"].as_str().unwrap_or("").to_string()
                }),
            _ => None,
        };
        let found = match own {
            Some(name) => Some((dir.to_path_buf(), name)),
            None => dir.parent().and_then(|p| self.of(p, family)),
        };
        self.known.insert(dir.to_path_buf(), found.clone());
        found
    }
}

/// `a/b/c`, `b/c`, `c`.
fn suffixes(path: &str) -> impl Iterator<Item = &str> {
    std::iter::once(path).chain(path.match_indices('/').map(|(i, _)| &path[i + 1..]))
}

/// The groups of every match of a pattern.
fn found<'t>(re: &Regex, text: &'t str) -> Vec<Vec<&'t str>> {
    re.captures_iter(text)
        .flatten()
        .map(|c| {
            c.iter()
                .skip(1)
                .map(|g| g.map_or("", |g| g.as_str()))
                .collect()
        })
        .collect()
}

macro_rules! pattern {
    ($name:ident, $re:expr) => {
        static $name: LazyLock<Regex> = LazyLock::new(|| Regex::new($re).expect("a valid pattern"));
    };
}

pattern!(
    TYPES,
    r"\b(?:class|interface|enum|record|struct|trait|module|object)\s+([A-Z]\w*)"
);
pattern!(NAMES, r"\b([A-Z]\w*)");
pattern!(
    REQUIRED,
    r#"\b(?:require|require_relative|require_once|include|include_once|load)\b[^'"\n]*['"]([^'"\n]+)['"]"#
);
pattern!(
    INCLUDED,
    r#"(?m)^[ \t]*#[ \t]*(?:include|import)[ \t]*["<]([^">\n]+)[">]"#
);
pattern!(
    MODULES,
    r#"(?:\bfrom|\bimport|\brequire|\bmock|\bimportActual|\brequireActual)\s*\(?\s*['"]([^'"\n]+)['"]"#
);
pattern!(PY_IMPORT, r"(?m)^[ \t]*import[ \t]+([^\n#]+)");
pattern!(
    PY_FROM,
    r"(?m)^[ \t]*from[ \t]+(\.*)([\w.]*)[ \t]+import[ \t]+(?:\(([^)]*)\)|([^\n#]*))"
);
pattern!(RUST_PATH, r"\b(\w+)\s*::");
pattern!(RUST_USE, r"(?s)\b(?:use|mod)\s+([^;{]*(?:\{[^;]*\})?)\s*;");
pattern!(RUST_ROOT, r"(?s)\bcrate::([A-Z*]|\{[^;]*)");
pattern!(RUST_PARENT, r"(?m)^(?:pub(?:\([^)]*\))? )?use super::");
pattern!(WORDS, r"(\w+)");
pattern!(QUOTED, r#""([\w./~-]+)""#);

/// The first names in `{a, b::{c, D}, E}`.
fn outermost(list: &str) -> Vec<&str> {
    let mut depth = 0;
    let mut out = Vec::new();
    let mut start = None;
    for (i, c) in list.char_indices() {
        match c {
            '{' => {
                depth += 1;
                start = (depth == 1).then_some(i + 1);
            }
            '}' | ',' => {
                if depth == 1 {
                    out.extend(start.and_then(|s| list.get(s..i)).map(str::trim));
                }
                if c == '}' {
                    depth -= 1;
                    if depth <= 0 {
                        break;
                    }
                }
                start = (depth == 1).then_some(i + 1);
            }
            _ => {}
        }
    }
    out
}

/// `path` without its extension, with `/`.
fn stem(path: &str) -> &str {
    let name = path.rfind('/').map_or(0, |i| i + 1);
    match path[name..].rfind('.') {
        Some(i) if i > 0 => &path[..name + i],
        _ => path,
    }
}

/// Joins a relative path to a folder, both with `/`.
fn joined(dir: &str, rel: &str) -> String {
    let mut parts: Vec<&str> = dir.split('/').collect();
    for p in rel.split('/') {
        match p {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            p => parts.push(p),
        }
    }
    parts.join("/")
}

fn links(path: &Path, text: &str, family: Family, above: &mut Above) -> Links {
    let mut out = Links::default();
    let whole = path.to_string_lossy().replace('\\', "/");
    let (dir, name) = whole.rsplit_once('/').unwrap_or(("", &whole));
    let folder = path.parent().unwrap_or(path);
    let bare = stem(&whole);
    let own = bare.rsplit('/').next().unwrap_or("");
    let up = dir.rsplit('/').next().unwrap_or("");
    let mut uses = |key: String| {
        out.uses.insert(key);
    };
    match family {
        Family::Java | Family::CSharp | Family::Php | Family::Ruby => {
            for g in found(&NAMES, text) {
                uses(g[0].to_string());
            }
            if matches!(family, Family::Php | Family::Ruby) {
                for g in found(&REQUIRED, text) {
                    let file = stem(g[0]).rsplit('/').next().unwrap_or("");
                    uses(format!("file:{file}"));
                }
            }
            out.provides.push(format!("file:{own}"));
            let types = found(&TYPES, text);
            out.provides
                .extend(types.into_iter().map(|g| g[0].to_string()));
        }
        Family::Cpp => {
            for g in found(&INCLUDED, text) {
                uses(format!("inc:{}", g[0].trim_start_matches(['.', '/'])));
            }
            // what a header declares is in the source file beside it, or
            // in one of its name in another folder
            if name
                .rsplit('.')
                .next()
                .is_some_and(|e| e.starts_with(['h', 'i']))
            {
                uses(format!("impl:{own}"));
            } else {
                out.provides.push(format!("impl:{own}"));
            }
            out.provides
                .extend(suffixes(&whole).map(|s| format!("inc:{s}")));
        }
        Family::Python => {
            let package = own == "__init__";
            let module = if package { dir } else { bare };
            let dotted = |s: &str| s.trim_matches('/').replace('/', ".");
            out.provides.push(format!("={module}"));
            out.provides.extend(suffixes(module).map(dotted));
            for g in found(&PY_IMPORT, text) {
                for m in g[0].split(',') {
                    uses(m.split_whitespace().next().unwrap_or("").to_string());
                }
            }
            for g in found(&PY_FROM, text) {
                let (dots, from) = (g[0].len(), g[1]);
                let names = format!("{}{}", g[2], g[3]);
                let names = names
                    .split(',')
                    .filter_map(|n| n.split_whitespace().next())
                    .collect::<Vec<_>>();
                if dots == 0 {
                    uses(from.to_string());
                    names.iter().for_each(|n| uses(format!("{from}.{n}")));
                } else {
                    let base = vec![".."; dots - 1].join("/");
                    let base = joined(&joined(dir, &base), &from.replace('.', "/"));
                    names.iter().for_each(|n| uses(format!("={base}/{n}")));
                    uses(format!("={base}"));
                }
            }
        }
        Family::Go => {
            for g in found(&QUOTED, text) {
                uses(format!("pkg:{}", g[0]));
            }
            // the files of a package need no import
            let mut package = format!("dir:{dir}");
            if let Some((top, module)) = above.of(folder, family) {
                let rel = folder.strip_prefix(top).map(model::slashes);
                package = match rel.as_deref() {
                    Ok("") | Err(_) => format!("pkg:{module}"),
                    Ok(rel) => format!("pkg:{module}/{rel}"),
                };
            }
            if name.ends_with("_test.go") {
                uses(format!("test:{dir}"));
                out.provides.push(format!("test:{dir}"));
            } else {
                out.provides.push(package.clone());
            }
            out.uses.insert(package);
        }
        Family::JavaScript => {
            for g in found(&MODULES, text) {
                let spec = g[0].split('?').next().unwrap_or("");
                let known = Path::new(spec);
                let spec = if family_is(known, family) {
                    stem(spec)
                } else {
                    spec
                };
                if spec.starts_with('.') {
                    uses(format!("={}", joined(dir, spec)));
                } else if let Some(rest) =
                    ["@/", "~/", "#"].iter().find_map(|p| spec.strip_prefix(p))
                {
                    uses(format!("~{}", rest.trim_start_matches('/')));
                } else {
                    // a folder set as the root, a path of tsconfig.json,
                    // or a package of the same repository
                    let mut parts = spec.split('/');
                    let first = parts.next().unwrap_or("");
                    let package = match parts.next().filter(|_| first.starts_with('@')) {
                        Some(second) => format!("{first}/{second}"),
                        None => first.to_string(),
                    };
                    uses(format!("npm:{package}"));
                    if spec.contains('/') {
                        uses(format!("~{spec}"));
                        let rest = spec.split_once('/').map_or("", |(_, r)| r);
                        uses(format!("~{rest}"));
                    }
                }
            }
            let index = own == "index";
            let names = if index { vec![bare, dir] } else { vec![bare] };
            for n in names {
                out.provides.push(format!("={n}"));
                out.provides.extend(suffixes(n).map(|s| format!("~{s}")));
            }
            if let Some((top, package)) = above.of(folder, family) {
                let rel = folder.strip_prefix(top).map(model::slashes);
                let main = matches!(own, "index" | "main" | "mod");
                if main && matches!(rel.as_deref(), Ok("" | "src" | "lib")) {
                    out.provides.push(format!("npm:{package}"));
                }
            }
        }
        Family::Rust => {
            let (top, krate) = above.of(folder, family).unwrap_or_default();
            let top = top.to_string_lossy().replace('\\', "/");
            let rel = whole.strip_prefix(&top).unwrap_or(&whole);
            let rel = rel.trim_start_matches('/');
            let root = |k: &str| format!("crate:{k}");
            let module = |m: &str| format!("{top}|{m}");
            let is_root = matches!(rel, "src/lib.rs" | "src/main.rs" | "lib.rs" | "main.rs");
            for g in found(&RUST_PATH, text) {
                uses(root(g[0]));
                uses(module(g[0]));
            }
            for g in found(&RUST_USE, text) {
                for w in found(&WORDS, g[0]) {
                    uses(module(w[0]));
                    uses(root(w[0]));
                }
            }
            // what is reached by the crate's own top, not by a module
            let by_top = found(&RUST_ROOT, text).iter().any(|g| {
                let big = |s: &str| s.starts_with(|c: char| c.is_uppercase() || c == '*');
                big(g[0]) || outermost(g[0]).into_iter().any(big)
            });
            if by_top && !is_root {
                uses(root(&krate));
            }
            if RUST_PARENT.is_match(text).unwrap_or(false) && !is_root {
                let parent = if own == "mod" {
                    dir.rsplit('/').nth(1).unwrap_or("")
                } else {
                    up
                };
                uses(if parent == "src" {
                    root(&krate)
                } else {
                    module(parent)
                });
            }
            if is_root {
                out.provides.push(root(&krate));
            } else {
                out.provides
                    .push(module(if own == "mod" { up } else { own }));
            }
        }
    }
    out
}

fn family_is(path: &Path, of: Family) -> bool {
    family(path) == Some(of)
}

/// The files of a family under some folders of this computer.
fn walk(dirs: &[PathBuf], of: Family) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut dirs = dirs.to_vec();
    let mut looked = 0;
    while let Some(dir) = dirs.pop() {
        for e in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
            let Ok(kind) = e.file_type() else { continue };
            let path = e.path();
            if kind.is_dir() {
                let name = e.file_name().to_string_lossy().into_owned();
                if !name.starts_with('.') && !model::SKIPPED.contains(&name.as_str()) {
                    dirs.push(path);
                }
                continue;
            }
            looked += 1;
            if looked > model::MAX_FILES {
                return out;
            }
            if family_is(&path, of) {
                out.push(path);
            }
        }
    }
    out
}

/// Files the tests below them all use without naming them.
fn for_all_below(path: &Path) -> bool {
    path.file_name().and_then(|n| n.to_str()).is_some_and(|n| {
        matches!(
            n,
            "conftest.py" | "spec_helper.rb" | "rails_helper.rb" | "test_helper.rb" | "Pest.php"
        )
    })
}

/// The files that use one of `saved`, and those themselves.
fn users(files: &[(PathBuf, Arc<Links>)], saved: &[PathBuf]) -> HashSet<PathBuf> {
    let mut by_name: HashMap<&str, Vec<usize>> = HashMap::new();
    for (i, (_, l)) in files.iter().enumerate() {
        for u in &l.uses {
            by_name.entry(u).or_default().push(i);
        }
    }
    let mut out: HashSet<PathBuf> = saved.iter().cloned().collect();
    let mut queue: VecDeque<usize> = (0..files.len())
        .filter(|i| out.contains(&files[*i].0))
        .collect();
    while let Some(i) = queue.pop_front() {
        for name in &files[i].1.provides {
            // each name once: its users are all found then
            for u in by_name.remove(name.as_str()).unwrap_or_default() {
                if out.insert(files[u].0.clone()) {
                    queue.push_back(u);
                }
            }
        }
    }
    out
}

impl Index {
    fn read(
        &mut self,
        projects: &[&Project],
        roots: &[PathBuf],
        of: Family,
    ) -> Vec<(PathBuf, Arc<Links>)> {
        let mut above = Above::default();
        let mut dirs: Vec<PathBuf> = projects
            .iter()
            .filter(|p| p.remote.is_none())
            .map(|p| p.dir.clone())
            .collect();
        // a crate or package without tests may be between: the whole
        // repository, when they are in one
        let tops: Vec<PathBuf> = dirs
            .iter()
            .filter_map(|d| d.ancestors().find(|a| a.join(".git").exists()))
            .map(Path::to_path_buf)
            .collect();
        // C#'s tests are a project beside the one they test
        let roots = roots
            .iter()
            .filter(|r| dirs.iter().any(|d| d.starts_with(r)));
        let roots: Vec<PathBuf> = roots.cloned().collect();
        dirs.extend(tops);
        dirs.extend(roots);
        let all = dirs.clone();
        dirs.retain(|d| !all.iter().any(|o| o != d && d.starts_with(o)));
        dirs.sort();
        dirs.dedup();
        let mut out = Vec::new();
        for path in walk(&dirs, of) {
            let Ok(m) = path.metadata() else { continue };
            let stamp = (m.modified().unwrap_or(SystemTime::UNIX_EPOCH), m.len());
            if let Some((t, len, l)) = self.here.get(&path) {
                if (*t, *len) == stamp {
                    out.push((path, l.clone()));
                    continue;
                }
            }
            if m.len() > 4_000_000 {
                continue;
            }
            let Ok(text) = std::fs::read_to_string(&path) else {
                continue;
            };
            let l = Arc::new(links(&path, &text, of, &mut above));
            self.here
                .insert(path.clone(), (stamp.0, stamp.1, l.clone()));
            out.push((path, l));
        }
        for p in projects {
            self.read_there(p, of, &mut above);
        }
        let there = self.there.iter().filter(|(p, _)| family_is(p, of));
        out.extend(there.map(|(p, l)| (p.clone(), l.clone())));
        out
    }

    /// The files of a project on a server that were not read yet.
    fn read_there(&mut self, project: &Project, of: Family, above: &mut Above) {
        let Some(r) = &project.remote else {
            return;
        };
        let local = |p: &str| nex_core::ssh::local_of(&r.server, p);
        let new: Vec<String> = r
            .files
            .iter()
            .filter(|f| family_is(Path::new(f), of) && !self.there.contains_key(&local(f)))
            .cloned()
            .collect();
        if new.is_empty() || new.len() > MAX_THERE {
            return;
        }
        let Ok(texts) = super::place::texts(&r.server, &new) else {
            return;
        };
        for (path, text) in texts {
            let path = local(&path);
            let l = links(&path, &text, of, above);
            self.there.insert(path, Arc::new(l));
        }
    }
}

/// The tests that `saved` can change the result of, by project. `texts`:
/// the saved files of servers as they are now. `roots`: the open folders of
/// this computer.
pub fn find(
    index: &Mutex<Index>,
    projects: &[Project],
    roots: &[PathBuf],
    saved: &[PathBuf],
    texts: &[(PathBuf, String)],
) -> Vec<Selection> {
    let mut families: Vec<Family> = saved.iter().filter_map(|p| family(p)).collect();
    families.sort_by_key(|f| *f as u8);
    families.dedup();
    let mut out = Vec::new();
    for of in families {
        let own: Vec<&Project> = projects
            .iter()
            .filter(|p| family_of(p.framework) == of)
            .collect();
        if own.is_empty() {
            continue;
        }
        let files = match index.lock() {
            Ok(mut index) => {
                for (path, text) in texts.iter().filter(|(p, _)| family_is(p, of)) {
                    let l = links(path, text, of, &mut Above::default());
                    index.there.insert(path.clone(), Arc::new(l));
                }
                index.read(&own, roots, of)
            }
            Err(_) => Vec::new(),
        };
        let changed = users(&files, saved);
        let below: Vec<&Path> = saved
            .iter()
            .filter(|p| for_all_below(p))
            .filter_map(|p| p.parent())
            .collect();
        for p in own {
            // a subtest of Go runs with its test
            let tests = || {
                p.cases.iter().filter(|c| {
                    c.found && !c.group && (p.framework != Framework::Go || c.id.path.len() == 1)
                })
            };
            let ids: Vec<CaseId> = tests()
                .filter(|c| {
                    changed.contains(&c.file) || below.iter().any(|d| c.file.starts_with(d))
                })
                .map(|c| c.id.clone())
                .collect();
            if ids.is_empty() {
                continue;
            }
            let all = ids.len() == tests().count();
            out.push(Selection {
                framework: p.framework,
                dir: p.dir.clone(),
                ids: if all { Vec::new() } else { ids },
            });
        }
    }
    out
}

/// Adds the tests of `more` to those of `to`.
pub fn merge(to: &mut Vec<Selection>, more: Vec<Selection>) {
    for m in more {
        let same = |s: &&mut Selection| s.framework == m.framework && s.dir == m.dir;
        match to.iter_mut().find(same) {
            Some(s) if s.ids.is_empty() || m.ids.is_empty() => s.ids.clear(),
            Some(s) => {
                let known: HashSet<CaseId> = s.ids.iter().cloned().collect();
                s.ids
                    .extend(m.ids.into_iter().filter(|i| !known.contains(i)));
            }
            None => to.push(m),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The tests affected by each of `saved` in a project of `files`.
    fn affected(name: &str, files: &[(&str, &str)], saved: &[&str]) -> Vec<String> {
        let top = super::super::run::scratch_dir().join(name);
        for (path, text) in files {
            let path = top.join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        }
        let roots = [top.clone()];
        let projects = model::scan(&roots);
        let index = Default::default();
        let mut show = |file: &&str| {
            find(&index, &projects, &roots, &[top.join(file)], &[])
                .iter()
                .map(|s| match s.ids.is_empty() {
                    true => "all".to_string(),
                    false => {
                        let names: Vec<String> = s.ids.iter().map(|i| i.path.join("/")).collect();
                        names.join(" ")
                    }
                })
                .collect::<Vec<_>>()
                .join(", ")
        };
        let out = saved.iter().map(&mut show).collect();
        let _ = std::fs::remove_dir_all(top.parent().unwrap());
        out
    }

    #[test]
    fn imports_lead_to_the_tests() {
        let js = [
            ("package.json", r#"{"devDependencies":{"jest":"1"}}"#),
            ("src/a.ts", "export const a = 1"),
            ("src/b/index.ts", "import {a} from '../a.js'"),
            ("src/c.ts", ""),
            (
                "test/b.test.ts",
                "import {b} from '@/b'; test('b', () => {})",
            ),
            (
                "test/c.test.ts",
                "const c = require('../src/c'); test('c', () => {})",
            ),
        ];
        let saved = ["src/a.ts", "src/c.ts", "test/b.test.ts", "package.json"];
        assert_eq!(affected("js", &js, &saved), ["b", "c", "b", ""]);
        let py = [
            ("pyproject.toml", "[project]"),
            ("pkg/__init__.py", ""),
            ("pkg/core.py", "x = 1"),
            ("pkg/mid.py", "from .core import x"),
            ("pkg/other.py", ""),
            ("tests/conftest.py", ""),
            (
                "tests/test_mid.py",
                "from pkg import mid\ndef test_m(): pass",
            ),
            (
                "tests/test_o.py",
                "import pkg.other as o\ndef test_o(): pass",
            ),
        ];
        let saved = ["pkg/core.py", "pkg/other.py", "tests/conftest.py"];
        assert_eq!(affected("py", &py, &saved), ["test_m", "test_o", "all"]);
    }

    #[test]
    fn packages_and_modules_lead_to_the_tests() {
        let go = [
            ("go.mod", "module ex.com/m"),
            ("a/a.go", "package a"),
            ("a/a_test.go", "package a\nfunc TestA(t *testing.T) {}"),
            ("b/b.go", "package b\nimport \"ex.com/m/a\""),
            ("b/b_test.go", "package b\nfunc TestB(t *testing.T) {}"),
        ];
        let saved = ["a/a.go", "b/b.go", "a/a_test.go"];
        assert_eq!(affected("go", &go, &saved), ["all", "TestB", "TestA"]);
        let test = "use super::*;\n#[test]\nfn t() {}";
        let rust = [
            ("Cargo.toml", "[package]\nname = \"x\""),
            ("src/lib.rs", "mod a;\nmod b;\nmod c;"),
            (
                "src/a.rs",
                &format!("pub fn f() {{}}\nmod tests {{ {test} }}"),
            ),
            (
                "src/b.rs",
                &format!("use crate::a;\nmod tests {{ {test} }}"),
            ),
            ("src/c.rs", &format!("mod tests {{ {test} }}")),
        ];
        let saved = ["src/a.rs", "src/c.rs"];
        assert_eq!(
            affected("rust", &rust, &saved),
            ["a/tests/t b/tests/t", "c/tests/t"]
        );
    }

    #[test]
    fn types_and_headers_lead_to_the_tests() {
        let cs = [
            ("App/App.csproj", "<Project/>"),
            ("App/Calc.cs", "public class Calc {}"),
            ("App/Lone.cs", "public class Lone {}"),
            (
                "Tests/Tests.csproj",
                r#"<Project><PackageReference Include="Microsoft.NET.Test.Sdk"/><PackageReference Include="xunit"/></Project>"#,
            ),
            (
                "Tests/T.cs",
                "public class T {\n  [Fact] public void Adds() { new Calc(); }\n}",
            ),
        ];
        let saved = ["App/Calc.cs", "App/Lone.cs"];
        assert_eq!(affected("cs", &cs, &saved), ["all", ""]);
        let cpp = [
            ("CMakeLists.txt", "find_package(GTest)"),
            ("include/calc.h", "int add(int, int);"),
            ("src/calc.cpp", "#include \"calc.h\""),
            ("src/z.cpp", ""),
            (
                "t/t.cpp",
                "#include <gtest/gtest.h>\n#include \"calc.h\"\nTEST(Calc, Adds) {}\n",
            ),
        ];
        let saved = ["include/calc.h", "src/calc.cpp", "src/z.cpp"];
        assert_eq!(affected("cpp", &cpp, &saved), ["all", "all", ""]);
    }

    #[test]
    fn runs_of_two_saves_are_one() {
        let of = |names: &[&str]| Selection {
            framework: Framework::Go,
            dir: "/p".into(),
            ids: names.iter().map(|n| model::tests::id("a", &[n])).collect(),
        };
        let mut to = vec![of(&["A"])];
        merge(&mut to, vec![of(&["A", "B"])]);
        assert_eq!(to[0].ids, of(&["A", "B"]).ids);
        merge(&mut to, vec![of(&[])]);
        assert!(to[0].ids.is_empty());
    }
}
