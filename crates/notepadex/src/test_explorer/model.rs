//! The projects with tests found in the open folders, their tests and
//! what the last runs said about them.

use super::place::{Listing, Remote};
use super::Status;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Framework {
    Cargo,
    Pytest,
    Jest,
    Vitest,
    Go,
    /// JUnit and TestNG.
    Maven,
    Gradle,
    /// xUnit, NUnit and MSTest.
    Dotnet,
    /// GoogleTest, Catch2 and doctest, built with CMake.
    CMake,
    PhpUnit,
    Pest,
    RSpec,
    Minitest,
}

impl Framework {
    pub fn name(self) -> &'static str {
        match self {
            Framework::Cargo => "cargo test",
            Framework::Pytest => "pytest",
            Framework::Jest => "Jest",
            Framework::Vitest => "Vitest",
            Framework::Go => "go test",
            Framework::Maven => "Maven",
            Framework::Gradle => "Gradle",
            Framework::Dotnet => "dotnet test",
            Framework::CMake => "CMake",
            Framework::PhpUnit => "PHPUnit",
            Framework::Pest => "Pest",
            Framework::RSpec => "RSpec",
            Framework::Minitest => "Minitest",
        }
    }

    /// Whether the profiler can record its tests (crate::profiler).
    pub fn profiles(self) -> bool {
        !matches!(
            self,
            Framework::Dotnet | Framework::PhpUnit | Framework::Pest
        )
    }

    /// Whether its tests are compiled programs, which are recorded from
    /// the outside. (Go's have a profiler in them.)
    pub fn compiled(self) -> bool {
        matches!(self, Framework::Cargo | Framework::CMake)
    }

    /// Whether single tests of it can be debugged: NotepadEX has no
    /// debugger for Java.
    pub fn debugs(self) -> bool {
        !matches!(self, Framework::Maven | Framework::Gradle)
    }

    /// Whether its projects are looked for with `kind` (see [`kind`]).
    pub fn is_of(self, kind: &str) -> bool {
        match self {
            Framework::Cargo => kind == "rust",
            Framework::Pytest => kind == "python",
            Framework::Go => kind == "go",
            Framework::Jest | Framework::Vitest => kind == "javascript",
            Framework::Maven | Framework::Gradle => kind == "java",
            Framework::Dotnet => kind == "csharp",
            Framework::CMake => kind == "cpp",
            Framework::PhpUnit | Framework::Pest => kind == "php",
            Framework::RSpec => kind == "spec",
            // its files may be named as RSpec's
            Framework::Minitest => kind == "minitest" || kind == "spec",
        }
    }

    pub fn javascript(self) -> bool {
        matches!(self, Framework::Jest | Framework::Vitest)
    }

    /// How a test's names read as one.
    pub fn join(self, path: &[String]) -> String {
        match self {
            Framework::Cargo => path.join("::"),
            Framework::Go => path.join("/"),
            Framework::Pytest => path.join("::").replace("::[", "["),
            Framework::Maven | Framework::Gradle | Framework::Dotnet => path.join("."),
            Framework::PhpUnit => path.join("::"),
            Framework::CMake => path.join(" / "),
            _ => path.join(" "),
        }
    }
}

/// A test (or a group) of a project: what holds it (a Cargo target, a
/// Python or JavaScript file, a Go package) and its names in there. An
/// empty path is the container itself.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Default)]
pub struct CaseId {
    pub container: String,
    pub path: Vec<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Case {
    pub id: CaseId,
    pub group: bool,
    pub file: PathBuf,
    /// 0-based, of its name and of its end.
    pub line: usize,
    pub end: usize,
    pub ignored: bool,
    /// Makes several tests when it runs.
    pub many: bool,
    /// The package or namespace it is in.
    pub scope: String,
    /// Found in the source; the others only showed up in a run (a
    /// parameter set, a subtest).
    pub found: bool,
    /// The name the tool gave it, when `id` is not that (Jest's `each`).
    pub reported: Option<Vec<String>>,
}

/// What a run said about a test.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Outcome {
    pub status: Status,
    pub seconds: Option<f64>,
    /// Why it failed, in a line.
    pub message: String,
    /// The failure and what the test printed.
    pub output: String,
    /// Where it failed: file, line (0-based) and the text of that line.
    pub at: Option<(PathBuf, usize, String)>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Project {
    pub framework: Framework,
    pub dir: PathBuf,
    /// Where it is, when that is a server.
    pub remote: Option<Remote>,
    pub name: String,
    /// Cargo: what `--lib` and `--bins` have to run. Go: the module.
    /// Maven: the project's path from the topmost one, when that is not
    /// itself. Gradle: the task that runs the tests. dotnet: the project
    /// file.
    pub lib: bool,
    pub bins: bool,
    pub module: String,
    pub cases: Vec<Case>,
    pub results: HashMap<CaseId, Outcome>,
}

// ---- finding them ----------------------------------------------------------

pub const SKIPPED: &[&str] = &[
    "target",
    "node_modules",
    "dist",
    "vendor",
    "venv",
    "env",
    "__pycache__",
    "site-packages",
    "coverage",
    "testdata",
    "_deps",
];

/// Files looked at in one search, so that a folder such as the home
/// folder does not take forever.
pub const MAX_FILES: usize = 100_000;

pub fn grammar(path: &Path) -> Option<&'static str> {
    Some(match path.extension()?.to_str()? {
        "rs" => "rust",
        "py" => "python",
        "go" => "go",
        "js" | "jsx" | "mjs" | "cjs" => "javascript",
        "ts" | "mts" | "cts" => "typescript",
        "tsx" => "tsx",
        "java" => "java",
        "cs" => "csharp",
        "cpp" | "cc" | "cxx" | "c++" => "cpp",
        "php" => "php",
        "rb" => "ruby",
        _ => return None,
    })
}

/// What decides which tools a file's tests can be of.
pub fn kind(path: &Path) -> Option<&'static str> {
    Some(match grammar(path)? {
        "javascript" | "typescript" | "tsx" => "javascript",
        "ruby" if path.to_str().is_some_and(|p| p.ends_with("_spec.rb")) => "spec",
        "ruby" => "minitest",
        g => g,
    })
}

/// Whether a file's name says it may hold tests.
pub fn candidate(path: &Path) -> bool {
    let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
        return false;
    };
    match grammar(path) {
        Some("rust") => true,
        Some("python") => {
            name.starts_with("test_") || name.ends_with("_test.py") || name == "tests.py"
        }
        Some("go") => name.ends_with("_test.go"),
        // by what they hold: any file of a test project may have tests
        Some("csharp") => !name.ends_with(".g.cs") && !name.ends_with(".Designer.cs"),
        Some("cpp") => true,
        Some("java") => {
            let stem = name.trim_end_matches(".java");
            stem.starts_with("Test")
                || ["Test", "Tests", "TestCase", "IT", "Spec"]
                    .iter()
                    .any(|e| stem.ends_with(e))
                || path.components().any(|c| c.as_os_str() == "test")
        }
        Some("php") => {
            name.ends_with("Test.php")
                || path
                    .components()
                    .any(|c| c.as_os_str() == "tests" || c.as_os_str() == "Tests")
        }
        Some("ruby") => {
            name.ends_with("_spec.rb") || name.ends_with("_test.rb") || name.starts_with("test_")
        }
        Some(_) => {
            name.contains(".test.")
                || name.contains(".spec.")
                || path.parent().is_some_and(|d| d.ends_with("__tests__"))
        }
        None => false,
    }
}

/// Whether a text may declare tests.
fn may_hold_tests(kind: &str, text: &str) -> bool {
    let has = |words: &[&str]| words.iter().any(|w| text.contains(w));
    match kind {
        "cpp" => has(&["TEST", "SCENARIO"]),
        "csharp" => has(&["Test", "Fact", "Theory"]),
        "java" => has(&["Test", "@Property", "@Example"]),
        "spec" | "minitest" => has(&["it ", "it(", "test", "Test", "specify", "scenario"]),
        _ => has(&["test", "Test", "it("]),
    }
}

/// C++ of others that is built with a project has tests of its own.
fn vendored(kind: &str, dir: &Path, root: &Path) -> bool {
    kind == "cpp"
        && dir.strip_prefix(root).is_ok_and(|rel| {
            rel.components().any(|c| {
                let c = c.as_os_str().to_string_lossy();
                matches!(
                    c.as_ref(),
                    "third_party"
                        | "third-party"
                        | "3rdparty"
                        | "extern"
                        | "external"
                        | "_deps"
                        | "out"
                        | "vcpkg_installed"
                ) || c.starts_with("build")
                    || c.starts_with("cmake-build")
            })
        })
}

/// `/` between the parts of a relative path, on every system.
pub fn slashes(p: &Path) -> String {
    p.components()
        .map(|c| c.as_os_str().to_string_lossy())
        .collect::<Vec<_>>()
        .join("/")
}

/// The Cargo target a source file of a crate belongs to, as `cargo test`
/// names it ("src" for the unit tests of the library and the program),
/// and the file's module path in it. `None` for a file that is in none.
fn cargo_target(is_file: impl Fn(&str) -> bool, rel: &str) -> Option<(String, Vec<String>)> {
    let parts: Vec<&str> = rel.trim_end_matches(".rs").split('/').collect();
    let modules = |from: usize| -> Vec<String> {
        let mut m: Vec<String> = parts[from..].iter().map(|s| s.to_string()).collect();
        if m.last().is_some_and(|l| l == "mod") {
            m.pop();
        }
        m
    };
    let root = |m: Vec<String>| match m.as_slice() {
        [one] if one == "lib" || one == "main" => Vec::new(),
        _ => m,
    };
    match parts.as_slice() {
        ["src", "bin", _] => Some((rel.to_string(), Vec::new())),
        ["src", "bin", name, ..] => Some((format!("src/bin/{name}/main.rs"), root(modules(3)))),
        ["src", ..] => Some(("src".into(), root(modules(1)))),
        [kind @ ("tests" | "examples" | "benches"), _] => {
            let _ = kind;
            Some((rel.to_string(), Vec::new()))
        }
        [kind @ ("tests" | "examples" | "benches"), name, ..] => {
            let main = format!("{kind}/{name}/main.rs");
            is_file(&main).then(|| (main, root(modules(2))))
        }
        // a crate whose files are beside its Cargo.toml
        [_] if rel != "build.rs" => Some(("src".into(), root(modules(0)))),
        _ => None,
    }
}

/// The container of a file of `project` and the names its tests start
/// with.
fn container_of(project: &Project, file: &Path) -> Option<(String, Vec<String>)> {
    let rel = match &project.remote {
        Some(r) => r.relative(file)?,
        None => slashes(file.strip_prefix(&project.dir).ok()?),
    };
    match project.framework {
        Framework::Cargo => cargo_target(
            |f| match &project.remote {
                Some(r) => r.has(f),
                None => project.dir.join(f).is_file(),
            },
            &rel,
        ),
        Framework::Go => {
            let dir = rel.rsplit_once('/').map_or(".", |(d, _)| d);
            Some((dir.to_string(), Vec::new()))
        }
        _ => Some((rel, Vec::new())),
    }
}

/// The tests of one file of a project.
pub fn cases_of(project: &Project, file: &Path, text: &str) -> Vec<Case> {
    let Some(grammar) = grammar(file) else {
        return Vec::new();
    };
    if project.framework.javascript() && text.contains("@playwright/test") {
        return Vec::new(); // run by Playwright, not by Jest or Vitest
    }
    let Some((container, prefix)) = container_of(project, file) else {
        return Vec::new();
    };
    nex_syntax::testcases::find(grammar, text)
        .into_iter()
        .map(|t| Case {
            id: CaseId {
                container: container.clone(),
                path: prefix.iter().cloned().chain(t.path).collect(),
            },
            group: t.group,
            file: file.to_path_buf(),
            line: t.line,
            end: t.end,
            ignored: t.ignored,
            many: t.many,
            scope: t.scope,
            found: true,
            reported: None,
        })
        .collect()
}

fn dir_name(dir: &Path) -> String {
    if let Some((_, path)) = nex_core::there::locate(dir) {
        let name = path.rsplit('/').next().filter(|n| !n.is_empty());
        return name.unwrap_or("/").to_string();
    }
    dir.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| dir.display().to_string())
}

/// The files a search looks at: this computer's, or what was read of a
/// server's.
trait Files {
    /// The folders and files in `dir`, by name; whether each is a folder.
    fn entries(&self, dir: &Path) -> Vec<(PathBuf, bool)>;
    fn read(&self, file: &Path) -> Option<String>;
    fn is_file(&self, path: &Path) -> bool;
    fn is_dir(&self, path: &Path) -> bool;
    fn remote(&self, _dir: &Path) -> Option<Remote> {
        None
    }
}

struct Here;

impl Files for Here {
    fn entries(&self, dir: &Path) -> Vec<(PathBuf, bool)> {
        let mut entries: Vec<_> = std::fs::read_dir(dir)
            .into_iter()
            .flatten()
            .flatten()
            .collect();
        entries.sort_by_key(|e| e.file_name());
        entries
            .into_iter()
            .filter_map(|e| Some((e.path(), e.file_type().ok()?.is_dir())))
            .collect()
    }

    fn read(&self, file: &Path) -> Option<String> {
        if std::fs::metadata(file).is_ok_and(|m| m.len() > 4_000_000) {
            return None;
        }
        std::fs::read_to_string(file).ok()
    }

    fn is_file(&self, path: &Path) -> bool {
        path.is_file()
    }

    fn is_dir(&self, path: &Path) -> bool {
        path.is_dir()
    }
}

struct There {
    listing: Listing,
    /// By stand-in: what is in the folders, and the files' text.
    dirs: HashMap<PathBuf, BTreeMap<PathBuf, bool>>,
    texts: HashMap<PathBuf, String>,
}

impl There {
    fn new(mut listing: Listing) -> There {
        let local = |p: &str| nex_core::ssh::local_of(&listing.server, p);
        let top = local("/");
        let mut dirs: HashMap<PathBuf, BTreeMap<PathBuf, bool>> = HashMap::new();
        for f in listing.files.iter() {
            let mut child = local(f);
            let mut is_dir = false;
            while let Some(dir) = child.parent().map(Path::to_path_buf) {
                if !dir.starts_with(&top) {
                    break;
                }
                let known = dirs.contains_key(&dir);
                dirs.entry(dir.clone()).or_default().insert(child, is_dir);
                if known {
                    break;
                }
                (child, is_dir) = (dir, true);
            }
        }
        let texts = std::mem::take(&mut listing.texts);
        let texts = texts.into_iter().map(|(p, t)| (local(&p), t)).collect();
        There {
            listing,
            dirs,
            texts,
        }
    }
}

impl Files for There {
    fn entries(&self, dir: &Path) -> Vec<(PathBuf, bool)> {
        let of = self.dirs.get(dir).into_iter().flatten();
        of.map(|(p, d)| (p.clone(), *d)).collect()
    }

    fn read(&self, file: &Path) -> Option<String> {
        self.texts.get(file).cloned()
    }

    fn is_file(&self, path: &Path) -> bool {
        let dir = path.parent().and_then(|d| self.dirs.get(d));
        dir.and_then(|d| d.get(path)) == Some(&false)
    }

    fn is_dir(&self, path: &Path) -> bool {
        self.dirs.contains_key(path)
    }

    fn remote(&self, dir: &Path) -> Option<Remote> {
        Some(Remote {
            server: self.listing.server.clone(),
            dir: nex_core::there::path_on(&self.listing.server, dir)?,
            files: self.listing.files.clone(),
        })
    }
}

/// The project folder `dir` is the top of, for files of `kind`.
fn project_at(files: &dyn Files, dir: &Path, kind: &str) -> Option<Project> {
    let new = |framework, name: String| Project {
        framework,
        dir: dir.to_path_buf(),
        remote: files.remote(dir),
        name,
        lib: false,
        bins: false,
        module: String::new(),
        cases: Vec::new(),
        results: HashMap::new(),
    };
    let any = |names: &[&str]| names.iter().any(|f| files.is_file(&dir.join(f)));
    // the files in `dir` with one of these endings
    let ending = |ends: &[&str]| -> Option<String> {
        let names = files.entries(dir).into_iter().filter(|(_, d)| !d);
        let mut names = names.filter_map(|(p, _)| Some(p.file_name()?.to_str()?.to_string()));
        names.find(|n| ends.iter().any(|e| n.ends_with(e)))
    };
    match kind {
        "rust" => {
            let toml = files.read(&dir.join("Cargo.toml"))?;
            let mut p = new(Framework::Cargo, crate::tasks::cargo_package(&toml)?);
            let has = |t: &str| toml.lines().any(|l| l.trim() == t);
            p.lib = has("[lib]") || files.is_file(&dir.join("src/lib.rs"));
            p.bins = has("[[bin]]")
                || files.is_file(&dir.join("src/main.rs"))
                || files.is_dir(&dir.join("src/bin"));
            Some(p)
        }
        "go" => {
            let text = files.read(&dir.join("go.mod"))?;
            let module = text
                .lines()
                .find_map(|l| l.trim().strip_prefix("module "))?
                .trim()
                .trim_matches('"')
                .to_string();
            let name = module.rsplit('/').next().unwrap_or(&module).to_string();
            let mut p = new(Framework::Go, name);
            p.module = module;
            Some(p)
        }
        "python" => [
            "pytest.ini",
            "pyproject.toml",
            "tox.ini",
            "setup.cfg",
            "setup.py",
        ]
        .iter()
        .any(|f| files.is_file(&dir.join(f)))
        .then(|| new(Framework::Pytest, dir_name(dir))),
        "java" => {
            if files.is_file(&dir.join("pom.xml")) {
                let mut p = new(Framework::Maven, dir_name(dir));
                // the topmost project that builds this one as a module
                let top = dir
                    .ancestors()
                    .skip(1)
                    .take_while(|d| {
                        files
                            .read(&d.join("pom.xml"))
                            .is_some_and(|t| t.contains("<module>"))
                    })
                    .last();
                p.module = top
                    .and_then(|t| dir.strip_prefix(t).ok())
                    .map(slashes)
                    .unwrap_or_default();
                return Some(p);
            }
            let text = ["build.gradle.kts", "build.gradle"]
                .iter()
                .find_map(|f| files.read(&dir.join(f)))?;
            let mut p = new(Framework::Gradle, dir_name(dir));
            // Android has a task for each kind of build
            p.module = if text.contains("com.android.") || text.contains("libs.plugins.android") {
                "testDebugUnitTest".into()
            } else {
                "test".into()
            };
            Some(p)
        }
        "csharp" => {
            let file = ending(&[".csproj"])?;
            let mut p = new(
                Framework::Dotnet,
                file.trim_end_matches(".csproj").to_string(),
            );
            p.module = file;
            Some(p)
        }
        "cpp" => {
            // the topmost CMakeLists.txt is the project's
            let own = |d: &Path| files.is_file(&d.join("CMakeLists.txt"));
            let above = dir.ancestors().skip(1).any(own);
            (own(dir) && !above).then(|| new(Framework::CMake, dir_name(dir)))
        }
        "php" => {
            let composer = files.read(&dir.join("composer.json"));
            if composer.is_none() && !any(&["phpunit.xml", "phpunit.xml.dist"]) {
                return None;
            }
            let pest = composer.is_some_and(|t| t.contains("\"pestphp/pest\""));
            let framework = if pest {
                Framework::Pest
            } else {
                Framework::PhpUnit
            };
            Some(new(framework, dir_name(dir)))
        }
        "spec" | "minitest" => {
            let top = any(&["Gemfile", "Rakefile", ".rspec"]) || ending(&[".gemspec"]).is_some();
            if !top {
                return None;
            }
            let gems = files.read(&dir.join("Gemfile")).unwrap_or_default();
            let spec = kind == "spec"
                && (any(&[".rspec"]) || gems.contains("rspec") || !gems.contains("minitest"));
            let framework = if spec {
                Framework::RSpec
            } else {
                Framework::Minitest
            };
            Some(new(framework, dir_name(dir)))
        }
        _ => {
            let text = files.read(&dir.join("package.json"))?;
            let config = |stem: &str| {
                ["js", "ts", "mjs", "mts", "cjs", "cts", "json"]
                    .iter()
                    .any(|e| files.is_file(&dir.join(format!("{stem}.config.{e}"))))
            };
            let framework = if text.contains("\"vitest\"") || config("vitest") {
                Framework::Vitest
            } else if text.contains("\"jest\"") || config("jest") {
                Framework::Jest
            } else {
                return None;
            };
            let name = serde_json::from_str::<serde_json::Value>(&text)
                .ok()
                .and_then(|v| v["name"].as_str().map(str::to_string))
                .unwrap_or_else(|| dir_name(dir));
            Some(new(framework, name))
        }
    }
}

/// Every project with tests in `roots`.
pub fn scan(roots: &[PathBuf]) -> Vec<Project> {
    scan_files(&Here, roots)
}

/// Every project with tests in a folder of a server, whose files were
/// read.
pub fn scan_remote(root: &Path, listing: Listing) -> Vec<Project> {
    scan_files(&There::new(listing), &[root.to_path_buf()])
}

fn scan_files(files: &dyn Files, roots: &[PathBuf]) -> Vec<Project> {
    let mut projects: Vec<Project> = Vec::new();
    // folder and grammar: the index of the project its files are of
    let mut owners: HashMap<(PathBuf, &'static str), Option<usize>> = HashMap::new();
    let mut seen = HashSet::new();
    let mut looked = 0;
    for root in roots {
        let mut dirs = vec![root.clone()];
        while let Some(dir) = dirs.pop() {
            if !seen.insert(dir.clone()) || looked > MAX_FILES {
                continue;
            }
            for (path, is_dir) in files.entries(&dir) {
                if is_dir {
                    let name = path.file_name().unwrap_or_default().to_string_lossy();
                    if !name.starts_with('.') && !SKIPPED.contains(&name.as_ref()) {
                        dirs.push(path);
                    }
                    continue;
                }
                looked += 1;
                if !candidate(&path) {
                    continue;
                }
                let Some(kind) = kind(&path).filter(|k| !vendored(k, &dir, root)) else {
                    continue;
                };
                let owner = *owners.entry((dir.clone(), kind)).or_insert_with(|| {
                    let found = dir
                        .ancestors()
                        .find_map(|d| project_at(files, d, kind))
                        .or_else(|| {
                            // these need no settings file: the open folder
                            let framework = match kind {
                                "python" => Framework::Pytest,
                                "spec" => Framework::RSpec,
                                "minitest" => Framework::Minitest,
                                _ => return None,
                            };
                            Some(Project {
                                framework,
                                dir: root.clone(),
                                remote: files.remote(root),
                                name: dir_name(root),
                                lib: false,
                                bins: false,
                                module: String::new(),
                                cases: Vec::new(),
                                results: HashMap::new(),
                            })
                        })?;
                    let known = projects
                        .iter()
                        .position(|p| p.framework == found.framework && p.dir == found.dir);
                    Some(known.unwrap_or_else(|| {
                        projects.push(found);
                        projects.len() - 1
                    }))
                });
                let Some(owner) = owner else { continue };
                let Some(text) = files.read(&path) else {
                    continue;
                };
                if !may_hold_tests(kind, &text) {
                    continue;
                }
                let cases = cases_of(&projects[owner], &path, &text);
                projects[owner].cases.extend(cases);
            }
        }
    }
    projects.retain(|p| !p.cases.is_empty());
    for p in &mut projects {
        p.sort();
    }
    projects.sort_by(|a, b| a.dir.cmp(&b.dir));
    projects
}

impl Project {
    /// In the order they are shown: by container and file, then as
    /// written, what a run added after the test it is of.
    fn sort(&mut self) {
        self.cases.sort_by(|a, b| {
            (&a.id.container, &a.file, a.line, !a.found).cmp(&(
                &b.id.container,
                &b.file,
                b.line,
                !b.found,
            ))
        });
    }

    /// Takes over what the last runs said from before a new search.
    pub fn keep_from(&mut self, old: Project) {
        let have: HashSet<CaseId> = self.cases.iter().map(|c| c.id.clone()).collect();
        let containers: HashSet<&str> = have.iter().map(|i| i.container.as_str()).collect();
        let mut added: Vec<Case> = old
            .cases
            .into_iter()
            .filter(|c| !c.found && !have.contains(&c.id))
            .filter(|c| containers.contains(c.id.container.as_str()) || c.id.container == "doc")
            .collect();
        // where the test they are of is now
        for c in &mut added {
            if let Some(p) = self.parent_of(&c.id) {
                (c.file, c.line, c.end) = (p.file.clone(), p.line, p.end);
            }
        }
        self.cases.extend(added);
        self.results = old.results;
        self.sort();
    }

    /// Reads one file again (a document being edited). Whether anything
    /// changed.
    pub fn rescan(&mut self, file: &Path, text: &str) -> bool {
        let new = cases_of(self, file, text);
        let old: Vec<&Case> = self
            .cases
            .iter()
            .filter(|c| c.found && c.file == file)
            .collect();
        if old.iter().copied().eq(new.iter()) {
            return false;
        }
        let ids: HashSet<&CaseId> = new.iter().map(|c| &c.id).collect();
        self.cases
            .retain(|c| !(c.file == file && (c.found || ids.contains(&c.id))));
        self.cases.extend(new);
        self.sort();
        true
    }

    /// The nearest known test or group `id` is in.
    fn parent_of(&self, id: &CaseId) -> Option<&Case> {
        (1..id.path.len()).rev().find_map(|n| {
            self.cases
                .iter()
                .find(|c| c.id.container == id.container && c.id.path == id.path[..n])
        })
    }

    /// The test or group of the source that `id` is, or was made by.
    pub fn source_of(&self, id: &CaseId) -> Option<&Case> {
        (1..=id.path.len()).rev().find_map(|n| {
            self.cases
                .iter()
                .find(|c| c.found && c.id.container == id.container && c.id.path == id.path[..n])
        })
    }

    pub fn case(&self, id: &CaseId) -> Option<&Case> {
        self.cases.iter().find(|c| c.id == *id)
    }

    /// The tests (not groups) at or inside `id`.
    pub fn tests_in<'a>(&'a self, id: &'a CaseId) -> impl Iterator<Item = &'a Case> + 'a {
        self.cases.iter().filter(move |c| {
            !c.group && c.id.container == id.container && c.id.path.starts_with(&id.path)
        })
    }

    /// Marks what is about to run.
    pub fn start(&mut self, selection: &[CaseId]) {
        let ids: Vec<CaseId> = if selection.is_empty() {
            self.cases
                .iter()
                .filter(|c| !c.group)
                .map(|c| c.id.clone())
                .collect()
        } else {
            selection
                .iter()
                .flat_map(|s| self.tests_in(s).map(|c| c.id.clone()))
                .collect()
        };
        // what a file or package itself failed with is asked again
        self.results.retain(|id, _| {
            !(id.path.is_empty()
                && (selection.is_empty() || selection.iter().any(|s| s.container == id.container)))
        });
        for id in ids {
            self.results.insert(
                id,
                Outcome {
                    status: Status::Running,
                    ..Default::default()
                },
            );
        }
    }

    /// The run ended: what did not report has not run.
    pub fn finish(&mut self) {
        self.results.retain(|_, o| o.status != Status::Running);
        self.finish_cleared();
    }

    /// Whether `id` or a test it is of is being run.
    fn running(&self, id: &CaseId) -> bool {
        (1..=id.path.len()).any(|n| {
            let of = CaseId {
                container: id.container.clone(),
                path: id.path[..n].to_vec(),
            };
            self.results
                .get(&of)
                .is_some_and(|o| o.status == Status::Running)
        })
    }

    /// The results were cleared: what only a run had shown goes.
    pub fn finish_cleared(&mut self) {
        let results = &self.results;
        self.cases
            .retain(|c| c.found || results.contains_key(&c.id));
    }

    /// Takes in what a tool said about a test.
    pub fn report(&mut self, mut id: CaseId, outcome: Outcome) {
        let mut reported = None;
        if self.framework.javascript() && !id.path.is_empty() && self.case(&id).is_none() {
            // a test of `each`: under the declaration that made it
            let maker = self.cases.iter().find(|c| {
                c.found
                    && !c.group
                    && c.id.container == id.container
                    && c.id.path.len() == id.path.len()
                    && c.id.path.iter().zip(&id.path).all(|(t, s)| fits(t, s))
            });
            if let Some(m) = maker {
                reported = Some(id.path.clone());
                let shown: Vec<&str> =
                    m.id.path
                        .iter()
                        .zip(&id.path)
                        .filter(|(t, s)| t != s)
                        .map(|(_, s)| s.as_str())
                        .collect();
                let shown = shown.join(" \u{203A} ");
                id.path = m.id.path.clone();
                id.path.push(shown);
            }
        }
        if (self.framework.javascript() || self.framework == Framework::CMake)
            && outcome.status == Status::Skipped
            && !id.path.is_empty()
            && !self.running(&id)
        {
            // Jest, Vitest and doctest list the tests they were not asked for as
            // skipped: what is known of them stays
            return;
        }
        if !id.path.is_empty() && self.case(&id).is_none() {
            let (file, line, end) = match self.parent_of(&id) {
                Some(p) => (p.file.clone(), p.line, p.end),
                None => self.place_of(&id),
            };
            self.cases.push(Case {
                id: id.clone(),
                group: false,
                file,
                line,
                end,
                ignored: false,
                many: false,
                scope: String::new(),
                found: false,
                reported,
            });
            self.sort();
        }
        if self.framework != Framework::Go {
            // `test_x` of `test_x[1]` never reports: it only holds it
            for n in 1..id.path.len() {
                let of = CaseId {
                    container: id.container.clone(),
                    path: id.path[..n].to_vec(),
                };
                if self
                    .results
                    .get(&of)
                    .is_some_and(|o| o.status == Status::Running)
                {
                    self.results.remove(&of);
                }
            }
        }
        // the library and the program can both have the test: the worse
        // counts
        if let Some(old) = self.results.get(&id) {
            let kept = old.status == Status::Failed
                && match outcome.status {
                    Status::Running => false,
                    // cargo says why after it said that
                    Status::Failed => outcome.output.is_empty(),
                    _ => true,
                };
            if kept {
                return;
            }
        }
        self.results.insert(id, outcome);
    }

    /// Where a test found only by running it is, as far as its names tell:
    /// a doc test's name is `src/lib.rs - area (line 6)`.
    fn place_of(&self, id: &CaseId) -> (PathBuf, usize, usize) {
        if id.container == "doc" {
            let name = id.path.concat();
            if let Some((file, rest)) = name.split_once(" - ") {
                let line = rest
                    .rsplit_once("(line ")
                    .and_then(|(_, n)| n.trim_end_matches(')').parse::<usize>().ok())
                    .unwrap_or(1);
                let line = line.saturating_sub(1);
                return (self.dir.join(file), line, line);
            }
        }
        let file = match self.framework {
            Framework::Go | Framework::Cargo => PathBuf::new(),
            // a class or a program that no file is known of
            _ if !self
                .cases
                .iter()
                .any(|c| c.found && c.id.container == id.container) =>
            {
                PathBuf::new()
            }
            _ => self.dir.join(&id.container),
        };
        (file, 0, 0)
    }
}

/// Whether `s` can be a title made from `template`: `%s`, `$name` and
/// `${...}` stand for any text.
pub fn fits(template: &str, s: &str) -> bool {
    fancy_regex::Regex::new(&format!("(?s)^{}$", title_pattern(template)))
        .ok()
        .and_then(|r| r.is_match(s).ok())
        .unwrap_or(false)
}

/// A regular expression (of Rust and of JavaScript) for a title.
pub fn title_pattern(template: &str) -> String {
    let c: Vec<char> = template.chars().collect();
    let mut out = String::new();
    let mut i = 0;
    while i < c.len() {
        let next = c.get(i + 1).copied().unwrap_or(' ');
        match c[i] {
            '%' if "sdifjopc#$".contains(next) => {
                out.push_str("[\\s\\S]*");
                i += 2;
            }
            '%' if next == '%' => {
                out.push('%');
                i += 2;
            }
            '$' if next == '{' => {
                let mut depth = 0;
                while i < c.len() {
                    match c[i] {
                        '{' => depth += 1,
                        '}' => depth -= 1,
                        _ => {}
                    }
                    i += 1;
                    if depth == 0 && c[i - 1] == '}' {
                        break;
                    }
                }
                out.push_str("[\\s\\S]*");
            }
            '$' if next.is_alphabetic() || next == '_' || next == '#' => {
                i += 2;
                while i < c.len() && (c[i].is_alphanumeric() || "_.".contains(c[i])) {
                    i += 1;
                }
                out.push_str("[\\s\\S]*");
            }
            ch => {
                if "\\^$.|?*+()[]{}/".contains(ch) {
                    out.push('\\');
                }
                out.push(ch);
                i += 1;
            }
        }
    }
    out
}

// ---- the tree ----------------------------------------------------------------

/// A row of the panel: a project, a container, a group or a test.
#[derive(Debug, Clone, PartialEq)]
pub struct Node {
    pub project: usize,
    /// `None`: the project itself.
    pub id: Option<CaseId>,
    pub label: String,
    /// A test, though it may hold others (a Go test with subtests).
    pub test: bool,
    pub depth: usize,
    pub children: Vec<usize>,
    pub place: Option<(PathBuf, usize)>,
    pub status: Status,
    pub seconds: Option<f64>,
    /// How many tests it holds, itself counted.
    pub tests: usize,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Tree {
    pub nodes: Vec<Node>,
    pub roots: Vec<usize>,
    pub passed: usize,
    pub failed: usize,
    pub skipped: usize,
    pub total: usize,
}

/// What a file, group or project shows for the tests in it.
fn combined(states: impl Iterator<Item = Status>) -> Status {
    let mut out = Status::None;
    let rank = |s: Status| match s {
        Status::None => 0,
        Status::Skipped => 1,
        Status::Passed => 2,
        Status::Failed => 3,
        Status::Running => 4,
    };
    for s in states {
        if rank(s) > rank(out) {
            out = s;
        }
    }
    out
}

/// The tree of `projects`: the tests whose names hold `filter`, and only
/// those that failed when `failed`.
pub fn tree(projects: &[Project], filter: &str, failed: bool) -> Tree {
    let mut t = Tree::default();
    let filter = filter.trim().to_lowercase();
    for (pi, p) in projects.iter().enumerate() {
        let status = |id: &CaseId| p.results.get(id).map(|o| o.status).unwrap_or_default();
        let root = t.nodes.len();
        t.nodes.push(Node {
            project: pi,
            id: None,
            label: p.name.clone(),
            test: false,
            depth: 0,
            children: Vec::new(),
            place: None,
            status: Status::None,
            seconds: None,
            tests: 0,
        });
        let mut at: BTreeMap<CaseId, usize> = BTreeMap::new();
        for c in &p.cases {
            if c.group {
                continue;
            }
            // a parameter set is not counted apart from its test's filter
            if !filter.is_empty() {
                let name = format!(
                    "{} {} {}",
                    p.name,
                    c.id.container,
                    p.framework.join(&c.id.path)
                );
                if !name.to_lowercase().contains(&filter) {
                    continue;
                }
            }
            if failed && status(&c.id) != Status::Failed {
                continue;
            }
            let mut parent = root;
            for n in 0..=c.id.path.len() {
                let id = CaseId {
                    container: c.id.container.clone(),
                    path: c.id.path[..n].to_vec(),
                };
                let last = n == c.id.path.len();
                if let Some(&i) = at.get(&id) {
                    parent = i;
                    continue;
                }
                let place = if last {
                    Some((c.file.clone(), c.line))
                } else if n == 0 {
                    let file = match p.framework {
                        Framework::Go => PathBuf::new(),
                        _ if c.file.as_os_str().is_empty() => PathBuf::new(),
                        _ if id.container == "src" || id.container == "doc" => PathBuf::new(),
                        _ => p.dir.join(&id.container),
                    };
                    Some((file, 0))
                } else {
                    let of = p.cases.iter().find(|g| g.id == id);
                    match of {
                        Some(g) => Some((g.file.clone(), g.line)),
                        // the suite of a TEST(suite, name) stands nowhere
                        None if p.framework == Framework::CMake => None,
                        None => Some((c.file.clone(), 0)),
                    }
                };
                let i = t.nodes.len();
                t.nodes.push(Node {
                    project: pi,
                    label: match n {
                        0 => match (p.framework, id.container.as_str()) {
                            (Framework::Cargo, "src") => "Unit tests".into(),
                            (Framework::Cargo, "doc") => "Doc tests".into(),
                            (Framework::Go, ".") => p.name.clone(),
                            (_, c) => c.to_string(),
                        },
                        _ => id.path[n - 1].clone(),
                    },
                    test: last,
                    depth: n + 1,
                    children: Vec::new(),
                    place: place.filter(|(f, _)| !f.as_os_str().is_empty()),
                    status: status(&id),
                    seconds: p.results.get(&id).and_then(|o| o.seconds),
                    tests: 0,
                    id: Some(id.clone()),
                });
                t.nodes[parent].children.push(i);
                at.insert(id, i);
                parent = i;
            }
        }
        if t.nodes[root].children.is_empty() {
            t.nodes.truncate(root);
            continue;
        }
        t.roots.push(root);
        // from the leaves up: children come after what holds them
        for i in (root..t.nodes.len()).rev() {
            let own = t.nodes[i].status;
            let children = t.nodes[i].children.clone();
            if children.is_empty() {
                t.nodes[i].tests = 1;
                t.total += 1;
                match own {
                    Status::Passed => t.passed += 1,
                    Status::Failed => t.failed += 1,
                    Status::Skipped => t.skipped += 1,
                    _ => {}
                }
                continue;
            }
            t.nodes[i].tests = children.iter().map(|&c| t.nodes[c].tests).sum();
            let below = combined(children.iter().map(|&c| t.nodes[c].status));
            t.nodes[i].status = combined([own, below].into_iter());
            if t.nodes[i].seconds.is_none() {
                let sum: f64 = children.iter().filter_map(|&c| t.nodes[c].seconds).sum();
                t.nodes[i].seconds = (sum > 0.0).then_some(sum);
            }
        }
    }
    t
}

#[cfg(test)]
pub mod tests {
    use super::*;

    pub fn id(container: &str, path: &[&str]) -> CaseId {
        CaseId {
            container: container.into(),
            path: path.iter().map(|s| s.to_string()).collect(),
        }
    }

    pub fn project(framework: Framework, files: &[(&str, &str)]) -> Project {
        let mut p = Project {
            framework,
            dir: PathBuf::from("/p"),
            remote: None,
            name: "demo".into(),
            lib: true,
            bins: false,
            module: "example.com/demo".into(),
            cases: Vec::new(),
            results: HashMap::new(),
        };
        for (f, text) in files {
            let cases = cases_of(&p, &p.dir.join(f), text);
            p.cases.extend(cases);
        }
        p.sort();
        p
    }

    fn passed() -> Outcome {
        Outcome {
            status: Status::Passed,
            ..Default::default()
        }
    }

    #[test]
    fn cargo_targets_and_modules() {
        let t =
            |rel: &str| cargo_target(|_| false, rel).map(|(c, m)| format!("{c}:{}", m.join("::")));
        assert_eq!(t("src/lib.rs").as_deref(), Some("src:"));
        assert_eq!(t("src/a/b.rs").as_deref(), Some("src:a::b"));
        assert_eq!(t("src/a/mod.rs").as_deref(), Some("src:a"));
        assert_eq!(t("src/bin/tool.rs").as_deref(), Some("src/bin/tool.rs:"));
        assert_eq!(
            t("src/bin/big/x.rs").as_deref(),
            Some("src/bin/big/main.rs:x")
        );
        assert_eq!(t("tests/api.rs").as_deref(), Some("tests/api.rs:"));
        assert_eq!(t("tests/common/mod.rs"), None);
        assert_eq!(t("build.rs"), None);
    }

    #[test]
    fn titles_with_placeholders() {
        assert!(fits("sum of %i is %i", "sum of 1 is 2"));
        assert!(fits("has ${n.name}!", "has x!"));
        assert!(fits("$a + $b.c", "1 + 2"));
        assert!(fits("costs $5 (now)", "costs $5 (now)"));
        assert!(!fits("sum of %i", "product of 1"));
    }

    #[test]
    fn tests_of_each_go_under_their_declaration() {
        let mut p = project(
            Framework::Vitest,
            &[(
                "a.test.ts",
                "describe('d', () => { it.each([1])('n %i', () => {}); it('x', () => {}) })",
            )],
        );
        p.start(&[]);
        p.report(id("a.test.ts", &["d", "n 1"]), passed());
        p.report(
            id("a.test.ts", &["d", "n 2"]),
            Outcome {
                status: Status::Failed,
                ..Default::default()
            },
        );
        p.report(id("a.test.ts", &["d", "x"]), passed());
        let t = tree(&[p.clone()], "", false);
        let mut shown = Vec::new();
        let mut stack = t.roots.clone();
        while let Some(i) = stack.pop() {
            let n = &t.nodes[i];
            shown.push(format!("{}{} {:?}", " ".repeat(n.depth), n.label, n.status));
            stack.extend(n.children.iter().rev());
        }
        assert_eq!(
            shown,
            [
                "demo Failed",
                " a.test.ts Failed",
                "  d Failed",
                "   n %i Failed",
                "    n 1 Passed",
                "    n 2 Failed",
                "   x Passed"
            ]
        );
        assert_eq!((t.total, t.passed, t.failed), (3, 2, 1));
        let made = p.case(&id("a.test.ts", &["d", "n %i", "n 2"])).unwrap();
        assert_eq!(made.reported, Some(vec!["d".into(), "n 2".into()]));
        // only the failed ones; and by name
        assert_eq!(tree(&[p.clone()], "", true).total, 1);
        assert_eq!(tree(&[p], "d x", false).total, 1);
    }

    #[test]
    fn a_new_search_keeps_the_results() {
        let text = "def test_a(): pass\n@pytest.mark.parametrize('n', [1])\ndef test_b(n): pass\n";
        let mut p = project(Framework::Pytest, &[("test_a.py", text)]);
        p.start(&[]);
        p.report(id("test_a.py", &["test_b", "[1]"]), passed());
        p.finish();
        assert_eq!(p.results.len(), 1);
        let moved = format!("import x\n{text}");
        assert!(p.rescan(Path::new("/p/test_a.py"), &moved));
        assert!(!p.rescan(Path::new("/p/test_a.py"), &moved));
        let mut new = project(Framework::Pytest, &[("test_a.py", &moved)]);
        new.keep_from(p);
        let b = new.case(&id("test_a.py", &["test_b", "[1]"])).unwrap();
        assert_eq!(b.line, 3);
        assert_eq!(tree(&[new], "", false).passed, 1);
    }

    #[test]
    fn finds_projects_in_folders() {
        let root = std::env::temp_dir().join(format!("nex-tests-{}", std::process::id()));
        let put = |f: &str, text: &str| {
            let f = root.join(f);
            std::fs::create_dir_all(f.parent().unwrap()).unwrap();
            std::fs::write(f, text).unwrap();
        };
        put("rs/Cargo.toml", "[package]\nname = \"r\"\n");
        put("rs/src/lib.rs", "#[test]\nfn a() {}\n");
        put("rs/target/x.rs", "#[test]\nfn no() {}\n");
        put("go/go.mod", "module example.com/m\n");
        put("go/a/a_test.go", "package a\nfunc TestX(t *testing.T) {}\n");
        put(
            "web/package.json",
            "{\"name\": \"w\", \"devDependencies\": {\"jest\": \"1\"}}",
        );
        put("web/src/a.spec.tsx", "test('t', () => {})\n");
        put(
            "web/e2e/b.spec.ts",
            "import {test} from '@playwright/test'\ntest('t', () => {})\n",
        );
        put("loose/test_x.py", "def test_x(): pass\n");
        let found = scan(std::slice::from_ref(&root));
        let _ = std::fs::remove_dir_all(&root);
        let mut names: Vec<String> = found
            .iter()
            .map(|p| format!("{:?} {} {}", p.framework, p.name, p.cases.len()))
            .collect();
        names.sort();
        assert_eq!(names[0], "Cargo r 1");
        assert_eq!(names[1], "Go m 1");
        assert_eq!(names[2], "Jest w 1");
        assert!(names[3].starts_with("Pytest nex-tests-"));
        assert_eq!(names.len(), 4);
    }
}
