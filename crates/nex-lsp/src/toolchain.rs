//! Toolchains besides Python's environments ([`crate::python`]): the
//! versions of Node.js, Rust, Go and Java installed on this machine by the
//! usual version managers, the one a project asks for in its version file,
//! and how the one chosen reaches the language servers, tasks, tests, the
//! debugger and terminals.
//!
//! Finding them only looks at files: no program is run.

use crate::config::Resolved;
use serde_json::{json, Value};
use std::ffi::OsString;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Lang {
    Node,
    Rust,
    Go,
    Java,
}

impl Lang {
    pub const ALL: [Lang; 4] = [Lang::Node, Lang::Rust, Lang::Go, Lang::Java];

    pub fn label(self) -> &'static str {
        match self {
            Lang::Node => "Node.js",
            Lang::Rust => "Rust",
            Lang::Go => "Go",
            Lang::Java => "Java",
        }
    }

    /// Its key in the settings file.
    pub fn id(self) -> &'static str {
        match self {
            Lang::Node => "node",
            Lang::Rust => "rust",
            Lang::Go => "go",
            Lang::Java => "java",
        }
    }

    /// The toolchain files of the language `name` (`nex_core::lang`) use.
    pub fn of_language(name: &str) -> Option<Lang> {
        Some(match name {
            "javascript.js" | "javascript" | "typescript" => Lang::Node,
            "rust" => Lang::Rust,
            "go" => Lang::Go,
            "java" | "kotlin" | "groovy" | "scala" => Lang::Java,
            _ => return None,
        })
    }

    /// Files that mark the folder of a project.
    pub fn markers(self) -> &'static [&'static str] {
        match self {
            Lang::Node => &["package.json", ".nvmrc", ".node-version"],
            Lang::Rust => &["Cargo.toml", "rust-toolchain.toml", "rust-toolchain"],
            Lang::Go => &["go.work", "go.mod", ".go-version"],
            Lang::Java => &[
                "pom.xml",
                "build.gradle",
                "build.gradle.kts",
                "settings.gradle",
                "settings.gradle.kts",
                "build.sbt",
                ".java-version",
                ".sdkmanrc",
            ],
        }
    }

    /// The program that tells an installation from any other folder.
    fn program(self) -> &'static str {
        match self {
            Lang::Node => "node",
            Lang::Rust => "rustc",
            Lang::Go => "go",
            Lang::Java => "javac",
        }
    }
}

/// An installed version.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Toolchain {
    pub lang: Lang,
    /// Its folder: `JAVA_HOME`, `GOROOT`, rustup's folder of the toolchain,
    /// or the one that holds `bin/node` (`node.exe` on Windows).
    pub home: PathBuf,
    /// `22.13.1`, when its files or its folder tell.
    pub version: Option<String>,
    /// What installed it (`nvm`, `SDKMAN!`), or for Rust and Java which one
    /// it is (`stable`, `Eclipse Adoptium`).
    pub source: String,
}

impl Toolchain {
    /// `Node.js 22.13`.
    pub fn short_label(&self) -> String {
        let name = self.lang.label();
        match (&self.version, self.lang) {
            // nightly, and toolchains built on this machine
            (_, Lang::Rust) if !numeric(&self.source) && self.source != "stable" => {
                format!("{name} {}", self.source)
            }
            // Java is known by its first number
            (Some(v), Lang::Java) => match java_numbers(v).first() {
                Some(major) => format!("{name} {major}"),
                None => format!("{name} {v}"),
            },
            (Some(v), _) => {
                let v: Vec<&str> = v.split('.').take(2).collect();
                format!("{name} {}", v.join("."))
            }
            (None, _) => format!("{name} ({})", self.source),
        }
    }

    /// `Node.js 22.13.1 (nvm)`.
    pub fn label(&self) -> String {
        let name = self.lang.label();
        match &self.version {
            Some(v) if *v == self.source => format!("{name} {v}"),
            Some(v) => format!("{name} {v} ({})", self.source),
            None => format!("{name} ({})", self.source),
        }
    }

    /// The folder of its programs.
    pub fn bin_dir(&self) -> PathBuf {
        let bin = self.home.join("bin");
        // Node.js on Windows has node.exe in its folder itself
        if self.lang == Lang::Node && !bin.is_dir() {
            self.home.clone()
        } else {
            bin
        }
    }

    /// The environment variables that make programs use it, `PATH` built
    /// on `path` (the current one when `None`).
    pub fn env_vars(&self, path: Option<OsString>) -> Vec<(String, String)> {
        let home = self.home.to_string_lossy().into_owned();
        let first = |dir: &Path| {
            let path = crate::install::path_with_in(dir, path.clone());
            ("PATH".to_string(), path.to_string_lossy().into_owned())
        };
        match self.lang {
            Lang::Node => vec![first(&self.bin_dir())],
            Lang::Go => vec![first(&self.bin_dir()), ("GOROOT".into(), home)],
            Lang::Java => vec![first(&self.bin_dir()), ("JAVA_HOME".into(), home)],
            Lang::Rust => {
                // rustup's own cargo and rustc start the toolchain this
                // variable names, and `cargo +nightly` goes on working
                let mut vars = vec![("RUSTUP_TOOLCHAIN".to_string(), file_name(&self.home))];
                if let Some(bin) = cargo_bin().filter(|b| has_program(b, "cargo")) {
                    vars.push(first(&bin));
                }
                vars
            }
        }
    }
}

/// `new` written over the variables of `into`.
pub fn set_vars(into: &mut Vec<(String, String)>, new: Vec<(String, String)>) {
    for (k, v) in new {
        match into.iter_mut().find(|(e, _)| *e == k) {
            Some(slot) => slot.1 = v,
            None => into.push((k, v)),
        }
    }
}

/// The `PATH` among `vars`.
pub fn path_of(vars: &[(String, String)]) -> Option<OsString> {
    let (_, v) = vars.iter().find(|(k, _)| k == "PATH")?;
    Some(OsString::from(v))
}

fn numeric(s: &str) -> bool {
    s.starts_with(|c: char| c.is_ascii_digit())
}

fn file_name(p: &Path) -> String {
    p.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| p.display().to_string())
}

fn has_program(dir: &Path, name: &str) -> bool {
    dir.join(name).is_file() || dir.join(format!("{name}.exe")).is_file()
}

/// Where the machine keeps things; the tests have their own.
#[derive(Debug, Clone, Default)]
struct Places {
    vars: std::collections::HashMap<String, PathBuf>,
    /// Folders of the system, such as `/usr/lib/jvm`, are looked in too.
    system: bool,
}

impl Places {
    fn here() -> Places {
        Places {
            vars: std::env::vars_os()
                .filter(|(_, v)| !v.is_empty())
                .filter_map(|(k, v)| Some((k.into_string().ok()?, PathBuf::from(v))))
                .collect(),
            system: true,
        }
    }

    fn var(&self, name: &str) -> Option<PathBuf> {
        self.vars.get(name).cloned()
    }

    fn home(&self) -> Option<PathBuf> {
        self.var("HOME").or_else(|| self.var("USERPROFILE"))
    }

    /// Folder `name` in the home folder.
    fn at_home(&self, name: &str) -> Option<PathBuf> {
        Some(self.home()?.join(name))
    }

    /// `var`'s folder, else `name` in the home folder.
    fn or_home(&self, var: &str, name: &str) -> Option<PathBuf> {
        self.var(var).or_else(|| self.at_home(name))
    }

    /// The folders asdf and mise install the versions of a tool in.
    fn managed(&self, asdf: &str, mise: &str) -> Vec<(PathBuf, &'static str)> {
        let mut out = Vec::new();
        if let Some(d) = self.or_home("ASDF_DATA_DIR", ".asdf") {
            out.push((d.join("installs").join(asdf), "asdf"));
        }
        let data = self
            .var("MISE_DATA_DIR")
            .or_else(|| Some(self.var("XDG_DATA_HOME")?.join("mise")))
            .or_else(|| Some(self.var("LOCALAPPDATA")?.join("mise")))
            .or_else(|| self.at_home(".local/share/mise"));
        if let Some(d) = data {
            out.push((d.join("installs").join(mise), "mise"));
        }
        out
    }

    /// Homebrew's formulas whose names start with `formula`.
    fn homebrew(&self, formula: &str) -> Vec<PathBuf> {
        if !self.system || cfg!(windows) {
            return Vec::new();
        }
        [
            "/opt/homebrew/opt",
            "/usr/local/opt",
            "/home/linuxbrew/.linuxbrew/opt",
        ]
        .iter()
        .flat_map(|d| all_in(Path::new(d)))
        .filter(|p| {
            let n = file_name(p);
            n == formula || n.starts_with(&format!("{formula}@"))
        })
        .collect()
    }
}

fn cargo_bin() -> Option<PathBuf> {
    Some(Places::here().or_home("CARGO_HOME", ".cargo")?.join("bin"))
}

fn all_in(dir: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut found: Vec<PathBuf> = entries.filter_map(|e| Some(e.ok()?.path())).collect();
    found.sort();
    found
}

/// The folders in `dir`, not the links: version managers link names such
/// as `current` and `lts` to them.
fn folders_in(dir: &Path) -> Vec<PathBuf> {
    let mut found = all_in(dir);
    found.retain(|p| p.symlink_metadata().is_ok_and(|m| m.is_dir()));
    found
}

/// The first version number in a folder's name: `go1.22.3.linux-amd64` as
/// `1.22.3`, `temurin-17.0.9+9` as `17.0.9`.
fn version_in(name: &str) -> Option<String> {
    let start = name.find(|c: char| c.is_ascii_digit())?;
    let end = name[start..]
        .find(|c: char| !c.is_ascii_digit() && c != '.')
        .map_or(name.len(), |i| start + i);
    let v = name[start..end].trim_matches('.');
    (!v.is_empty()).then(|| v.to_string())
}

fn numbers(version: &str) -> Vec<u64> {
    version.split('.').map_while(|p| p.parse().ok()).collect()
}

/// `1.8.0` and `8` are the same Java.
fn java_numbers(version: &str) -> Vec<u64> {
    let mut n = numbers(&version.replace('_', "."));
    if n.len() > 1 && n[0] == 1 {
        n.remove(0);
    }
    n
}

/// The value of `key` in a file of `KEY="value"` lines.
fn release_value(text: &str, key: &str) -> Option<String> {
    text.lines().find_map(|l| {
        let (k, v) = l.split_once('=')?;
        (k.trim() == key).then(|| v.trim().trim_matches('"').to_string())
    })
}

/// The version of the Rust toolchain at `home`, from the manifest rustup
/// keeps in it.
fn rust_version(home: &Path) -> Option<String> {
    use std::io::BufRead;
    let manifest = home
        .join("lib")
        .join("rustlib")
        .join("multirust-channel-manifest.toml");
    let mut lines = std::io::BufReader::new(std::fs::File::open(manifest).ok()?)
        .lines()
        .map_while(Result::ok);
    lines.find(|l| l == "[pkg.rustc]")?;
    // version = "1.84.0 (9fc6b4312 2025-01-07)"
    let line = lines
        .take_while(|l| !l.starts_with('['))
        .find(|l| l.starts_with("version"))?;
    let v = line.split('"').nth(1)?.split(' ').next()?;
    Some(v.to_string())
}

/// The installation of `lang` in folder `home`, when there is one.
fn at(lang: Lang, home: &Path, source: &str) -> Option<Toolchain> {
    let program = lang.program();
    let plain = lang == Lang::Node && has_program(home, program);
    if !plain && !has_program(&home.join("bin"), program) {
        return None;
    }
    let read = |f: &str| std::fs::read_to_string(home.join(f)).unwrap_or_default();
    let mut source = source.to_string();
    let version = match lang {
        // the folder's name, else the header Node.js comes with
        Lang::Node => {
            let name = file_name(home);
            let name = match name.as_str() {
                // fnm: v22.13.1/installation
                "installation" => home.parent().map(file_name).unwrap_or_default(),
                _ => name,
            };
            let named = version_in(&name).filter(|v| v.contains('.'));
            named.or_else(|| {
                let header = read("include/node/node_version.h");
                let part = |key: &str| {
                    header.lines().find_map(|l| {
                        let rest = l.strip_prefix("#define ")?.strip_prefix(key)?;
                        rest.trim().parse::<u64>().ok()
                    })
                };
                Some(format!(
                    "{}.{}.{}",
                    part("NODE_MAJOR_VERSION ")?,
                    part("NODE_MINOR_VERSION ")?,
                    part("NODE_PATCH_VERSION ")?
                ))
            })
        }
        Lang::Rust => {
            source = rust_channel(&file_name(home));
            rust_version(home).or_else(|| Some(source.clone()).filter(|s| numeric(s)))
        }
        Lang::Go => version_in(read("VERSION").lines().next().unwrap_or_default())
            .or_else(|| version_in(&file_name(home))),
        Lang::Java => {
            let release = read("release");
            if let Some(by) = release_value(&release, "IMPLEMENTOR").filter(|v| v != "N/A") {
                source = by;
            }
            release_value(&release, "JAVA_VERSION").or_else(|| version_in(&file_name(home)))
        }
    };
    Some(Toolchain {
        lang,
        home: home.to_path_buf(),
        version,
        source,
    })
}

/// A toolchain's name without the machine it is for:
/// `nightly-2026-11-02-x86_64-unknown-linux-gnu` as `nightly-2026-11-02`.
fn rust_channel(name: &str) -> String {
    let machines = [
        "-x86_64-",
        "-aarch64-",
        "-i686-",
        "-i586-",
        "-arm",
        "-riscv64",
        "-powerpc",
        "-s390x-",
        "-loongarch64-",
    ];
    let end = machines.iter().filter_map(|m| name.find(m)).min();
    name[..end.unwrap_or(name.len())].to_string()
}

/// The versions of `lang` installed on this machine, the newest first.
pub fn detect(lang: Lang) -> Vec<Toolchain> {
    detect_in(lang, &Places::here())
}

/// Adds the versions in `dir`, each in a folder of its own (or `below` it).
fn versions<'a>(
    homes: &mut Vec<(PathBuf, &'a str)>,
    dir: Option<PathBuf>,
    below: &str,
    source: &'a str,
) {
    for d in dir.iter().flat_map(|d| folders_in(d)) {
        let d = if below.is_empty() { d } else { d.join(below) };
        homes.push((d, source));
    }
}

fn detect_in(lang: Lang, places: &Places) -> Vec<Toolchain> {
    // (folder, what installed it); the first to name a folder names it
    let mut homes: Vec<(PathBuf, &str)> = Vec::new();
    match lang {
        Lang::Node => {
            let nvm = places
                .var("NVM_DIR")
                .or_else(|| places.at_home(".nvm"))
                .into_iter()
                .chain(places.var("XDG_CONFIG_HOME").map(|d| d.join("nvm")))
                .chain(places.at_home(".config/nvm"));
            for d in nvm {
                versions(&mut homes, Some(d.join("versions").join("node")), "", "nvm");
            }
            // nvm for Windows
            let nvm = places.var("NVM_HOME");
            let nvm = nvm.or_else(|| Some(places.var("APPDATA")?.join("nvm")));
            versions(&mut homes, nvm, "", "nvm");
            let fnm = places
                .var("FNM_DIR")
                .into_iter()
                .chain(places.var("XDG_DATA_HOME").map(|d| d.join("fnm")))
                .chain(places.at_home(".local/share/fnm"))
                .chain(places.at_home(".fnm"))
                .chain(places.at_home("Library/Application Support/fnm"))
                .chain(places.var("APPDATA").map(|d| d.join("fnm")));
            for d in fnm {
                versions(
                    &mut homes,
                    Some(d.join("node-versions")),
                    "installation",
                    "fnm",
                );
            }
            let volta = places
                .or_home("VOLTA_HOME", ".volta")
                .into_iter()
                .chain(places.var("LOCALAPPDATA").map(|d| d.join("Volta")));
            for d in volta {
                versions(&mut homes, Some(d.join("tools/image/node")), "", "Volta");
            }
            let nodenv = places.or_home("NODENV_ROOT", ".nodenv");
            versions(&mut homes, nodenv.map(|d| d.join("versions")), "", "nodenv");
            let n = places.var("N_PREFIX").or_else(|| places.at_home("n"));
            versions(&mut homes, n.map(|d| d.join("n/versions/node")), "", "n");
            if places.system {
                versions(
                    &mut homes,
                    Some("/usr/local/n/versions/node".into()),
                    "",
                    "n",
                );
            }
            for (d, by) in places.managed("nodejs", "node") {
                versions(&mut homes, Some(d), "", by);
            }
            let brew = places.homebrew("node");
            homes.extend(brew.into_iter().map(|d| (d, "Homebrew")));
        }
        Lang::Rust => {
            // links too: `rustup toolchain link` makes them
            let rustup = places.or_home("RUSTUP_HOME", ".rustup");
            for d in rustup.iter().flat_map(|d| all_in(&d.join("toolchains"))) {
                homes.push((d, "rustup"));
            }
        }
        Lang::Go => {
            // go install golang.org/dl/go1.22.3@latest
            versions(&mut homes, places.at_home("sdk"), "", "Go SDK");
            let goenv = places.or_home("GOENV_ROOT", ".goenv");
            versions(&mut homes, goenv.map(|d| d.join("versions")), "", "goenv");
            versions(&mut homes, places.at_home(".gvm/gos"), "", "gvm");
            for (d, by) in places.managed("golang", "go") {
                versions(&mut homes, Some(d.clone()), "", by);
                versions(&mut homes, Some(d), "go", by);
            }
            // those the go command downloaded for a go.mod
            let modules = places.var("GOMODCACHE").or_else(|| {
                let gopath = places.or_home("GOPATH", "go")?;
                Some(std::env::split_paths(&gopath).next()?.join("pkg/mod"))
            });
            versions(
                &mut homes,
                modules.map(|d| d.join("golang.org")),
                "",
                "downloaded by Go",
            );
            let brew = places.homebrew("go");
            homes.extend(brew.into_iter().map(|d| (d.join("libexec"), "Homebrew")));
            if places.system {
                // Debian's golang-1.22
                for d in all_in(Path::new("/usr/lib")) {
                    if file_name(&d).starts_with("go-1.") {
                        homes.push((d, "system"));
                    }
                }
                homes.push(("/usr/local/go".into(), "system"));
                homes.push((r"C:\Program Files\Go".into(), "system"));
            }
        }
        Lang::Java => {
            let sdkman = places.or_home("SDKMAN_DIR", ".sdkman");
            versions(
                &mut homes,
                sdkman.map(|d| d.join("candidates/java")),
                "",
                "SDKMAN!",
            );
            // IntelliJ IDEA's downloads
            versions(&mut homes, places.at_home(".jdks"), "", "JDK");
            versions(&mut homes, places.at_home(".jdks"), "Contents/Home", "JDK");
            let gradle = places.or_home("GRADLE_USER_HOME", ".gradle");
            versions(&mut homes, gradle.map(|d| d.join("jdks")), "", "Gradle");
            for (d, by) in places.managed("java", "java") {
                versions(&mut homes, Some(d.clone()), "", by);
                versions(&mut homes, Some(d), "Contents/Home", by);
            }
            let macs = places.at_home("Library/Java/JavaVirtualMachines");
            versions(&mut homes, macs, "Contents/Home", "JDK");
            let brew = places.homebrew("openjdk");
            for d in brew {
                homes.push((d.join("libexec/openjdk.jdk/Contents/Home"), "Homebrew"));
                homes.push((d.join("libexec"), "Homebrew"));
            }
            if places.system {
                versions(&mut homes, Some("/usr/lib/jvm".into()), "", "system");
                let macs = Some("/Library/Java/JavaVirtualMachines".into());
                versions(&mut homes, macs, "Contents/Home", "JDK");
                if let Some(programs) = places.var("ProgramFiles") {
                    for by in [
                        "Java",
                        "Eclipse Adoptium",
                        "Microsoft",
                        "Zulu",
                        "Amazon Corretto",
                        "BellSoft",
                        "Semeru",
                    ] {
                        versions(&mut homes, Some(programs.join(by)), "", "JDK");
                    }
                }
            }
            homes.extend(places.var("JAVA_HOME").map(|d| (d, "JAVA_HOME")));
        }
    }
    // the one on PATH, wherever it came from
    if lang != Lang::Rust && places.system {
        homes.extend(on_path(lang).map(|d| (d, "system")));
    }
    let mut found: Vec<Toolchain> = Vec::new();
    let mut seen = Vec::new();
    for (home, source) in homes {
        let real = std::fs::canonicalize(&home).unwrap_or_else(|_| home.clone());
        if seen.contains(&real) {
            continue;
        }
        if let Some(t) = at(lang, &home, source) {
            seen.push(real);
            found.push(t);
        }
    }
    // the newest first; stable before Rust's other toolchains
    found.sort_by_key(|t| std::cmp::Reverse(order(t)));
    found
}

fn order(t: &Toolchain) -> (bool, Vec<u64>) {
    let version = t.version.as_deref().unwrap_or_default();
    match t.lang {
        Lang::Java => (false, java_numbers(version)),
        Lang::Rust => (t.source == "stable", numbers(version)),
        _ => (false, numbers(version)),
    }
}

/// The folder of the `lang` on `PATH`, its links followed.
fn on_path(lang: Lang) -> Option<PathBuf> {
    let found = crate::install::which_all(lang.program(), None, "");
    let program = found.into_iter().next()?;
    let real = std::fs::canonicalize(program).ok()?;
    let dir = real.parent()?;
    if dir.file_name().is_some_and(|n| n == "bin") {
        dir.parent().map(Path::to_path_buf)
    } else {
        Some(dir.to_path_buf())
    }
}

/// What a project, or a folder above it, says which version to use.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pin {
    /// `.nvmrc`.
    pub file: String,
    /// `v22`, `lts/jod`, `17.0.9-tem`.
    pub version: String,
}

/// The version of `lang` the project at `root` asks for. rustup and the go
/// command read `rust-toolchain.toml` and `go.mod` themselves, so for Rust
/// there is none, and for Go only the files of version managers count.
pub fn pin(lang: Lang, root: &Path) -> Option<Pin> {
    if lang == Lang::Rust {
        return None;
    }
    root.ancestors().find_map(|dir| pin_in(lang, dir))
}

fn pin_in(lang: Lang, dir: &Path) -> Option<Pin> {
    let read = |f: &str| std::fs::read_to_string(dir.join(f)).ok();
    let pin = |file: &str, version: &str| {
        let version = version.trim().trim_matches(['"', '\'']);
        (!version.is_empty()).then(|| Pin {
            file: file.into(),
            version: version.into(),
        })
    };
    // the first line that is not a comment
    let line = |file: &str| {
        let text = read(file)?;
        let l = text
            .lines()
            .map(|l| l.split('#').next().unwrap_or_default().trim())
            .find(|l| !l.is_empty())?;
        pin(file, l)
    };
    let own = match lang {
        Lang::Node => line(".nvmrc")
            .or_else(|| line(".node-version"))
            .or_else(|| {
                let v: Value = serde_json::from_str(&read("package.json")?).ok()?;
                pin("package.json", v["volta"]["node"].as_str()?)
            }),
        Lang::Go => line(".go-version"),
        Lang::Java => line(".java-version")
            .or_else(|| pin(".sdkmanrc", &release_value(&read(".sdkmanrc")?, "java")?)),
        Lang::Rust => None,
    };
    let names: &[&str] = match lang {
        Lang::Node => &["nodejs", "node"],
        Lang::Go => &["golang", "go"],
        Lang::Java => &["java"],
        Lang::Rust => &[],
    };
    own.or_else(|| {
        // asdf: `nodejs 22.13.1`
        read(".tool-versions")?.lines().find_map(|l| {
            let mut words = l.split_whitespace();
            let name = words.next()?;
            names
                .contains(&name)
                .then(|| pin(".tool-versions", words.next()?))?
        })
    })
    .or_else(|| {
        ["mise.toml", ".mise.toml"]
            .iter()
            .find_map(|f| pin(f, &mise_version(&read(f)?, names)?))
    })
}

/// The version of a tool in the `[tools]` of a `mise.toml`: `node = "22"`,
/// or the first of `node = ["22", "20"]`.
fn mise_version(toml: &str, names: &[&str]) -> Option<String> {
    let mut tools = false;
    toml.lines().find_map(|l| {
        let l = l.trim();
        if l.starts_with('[') {
            tools = l == "[tools]";
        }
        let (k, v) = l.split_once('=').filter(|_| tools)?;
        let quote = |c| c == '"' || c == '\'';
        if !names.contains(&k.trim().trim_matches(quote)) {
            return None;
        }
        v.split(quote).nth(1).map(str::to_string)
    })
}

/// Node.js's long-term releases by name.
const LTS: &[(&str, u64)] = &[
    ("argon", 4),
    ("boron", 6),
    ("carbon", 8),
    ("dubnium", 10),
    ("erbium", 12),
    ("fermium", 14),
    ("gallium", 16),
    ("hydrogen", 18),
    ("iron", 20),
    ("jod", 22),
    ("krypton", 24),
];

/// The one of `found` (the newest first) that `pin` asks for.
pub fn pinned<'a>(pin: &Pin, found: &'a [Toolchain]) -> Option<&'a Toolchain> {
    let lang = found.first()?.lang;
    let wanted = pin.version.to_ascii_lowercase();
    // a version manager's own name for it: temurin-17.0.9+9
    if let Some(t) = found
        .iter()
        .find(|t| file_name(&t.home).eq_ignore_ascii_case(&wanted))
    {
        return Some(t);
    }
    let of = |t: &Toolchain| {
        let v = t.version.as_deref().unwrap_or_default();
        match lang {
            Lang::Java => java_numbers(v),
            _ => numbers(v),
        }
    };
    if lang == Lang::Node {
        if ["node", "latest", "current", "stable"].contains(&wanted.as_str()) {
            return found.first();
        }
        if let Some(name) = wanted.strip_prefix("lts/") {
            let major = LTS.iter().find(|(n, _)| *n == name).map(|(_, m)| *m);
            return found.iter().find(|t| match (of(t).first(), major) {
                (Some(m), Some(major)) => *m == major,
                (Some(m), None) => name == "*" && m % 2 == 0,
                _ => false,
            });
        }
    }
    let version = version_in(&wanted)?;
    let parts = match lang {
        Lang::Java => java_numbers(&version),
        _ => numbers(&version),
    };
    // `22` is any 22, `22.13` any 22.13
    found
        .iter()
        .find(|t| !parts.is_empty() && of(t).starts_with(&parts))
}

/// The servers that work with the project's toolchain. Those of JavaScript
/// run on a Node.js of their own.
pub(crate) const SERVERS: &[(&str, Lang)] = &[
    ("rust-analyzer", Lang::Rust),
    ("gopls", Lang::Go),
    ("jdtls", Lang::Java),
];

/// Gives server `r` the toolchain `t`, when it is a server of its language.
pub fn apply(r: &mut Resolved, t: &Toolchain) {
    if !SERVERS.contains(&(r.id.as_str(), t.lang)) {
        return;
    }
    match t.lang {
        Lang::Rust | Lang::Go => {
            let vars = t.env_vars(path_of(&r.env));
            set_vars(&mut r.env, vars);
        }
        // it runs on a newer Java than most projects: only told of theirs
        Lang::Java => {
            let version = t.version.as_deref().map(java_numbers).unwrap_or_default();
            let Some(major) = version.first() else { return };
            let name = match major {
                ..=8 => format!("JavaSE-1.{major}"),
                _ => format!("JavaSE-{major}"),
            };
            let mut settings = r.settings.take().unwrap_or_else(|| json!({}));
            let list = &settings["java"]["configuration"]["runtimes"];
            // the user's own stay, but not as the default
            let mut runtimes = list.as_array().cloned().unwrap_or_default();
            runtimes.retain(|o| o["name"] != name.as_str());
            for o in runtimes.iter_mut().filter_map(Value::as_object_mut) {
                o.remove("default");
            }
            runtimes.push(json!({"name": name, "path": t.home, "default": true}));
            let patch = json!({"java": {
                "configuration": {"runtimes": runtimes},
                "import": {"gradle": {"java": {"home": t.home}}},
            }});
            crate::python::merge(&mut settings, &patch);
            r.settings = Some(settings);
        }
        Lang::Node => {}
    }
}

/// The toolchain of `lang` chosen for the project at `root` among `chosen`
/// (project folder, toolchain): that of the nearest folder that holds
/// `root`, else of the first project inside it.
pub fn for_root<'a>(
    chosen: &'a [(PathBuf, Toolchain)],
    lang: Lang,
    root: &Path,
) -> Option<&'a Toolchain> {
    let of = || chosen.iter().filter(|(_, t)| t.lang == lang);
    of().filter(|(r, _)| root.starts_with(r))
        .max_by_key(|(r, _)| r.components().count())
        .or_else(|| of().find(|(r, _)| r.starts_with(root)))
        .map(|(_, t)| t)
}

/// The folder of the project with a toolchain of `lang` that holds `dir`.
pub fn project_of<'a>(
    chosen: &'a [(PathBuf, Toolchain)],
    lang: Lang,
    dir: &Path,
) -> Option<&'a Path> {
    chosen
        .iter()
        .filter(|(r, t)| t.lang == lang && dir.starts_with(r))
        .map(|(r, _)| r.as_path())
        .max_by_key(|r| r.components().count())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Launch;

    fn temp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("nex-tc-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn write(path: PathBuf, text: &str) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    fn places(home: &Path) -> Places {
        Places {
            vars: [("HOME".to_string(), home.to_path_buf())].into(),
            system: false,
        }
    }

    fn labels(lang: Lang, home: &Path) -> Vec<String> {
        let found = detect_in(lang, &places(home));
        found.iter().map(Toolchain::label).collect()
    }

    #[test]
    fn finds_node_versions() {
        let home = temp("node");
        write(home.join(".nvm/versions/node/v9.11.2/bin/node"), "");
        write(home.join(".nvm/versions/node/v22.13.1/bin/node"), "");
        // not a finished installation
        std::fs::create_dir_all(home.join(".nvm/versions/node/v18.0.0")).unwrap();
        write(
            home.join(".local/share/fnm/node-versions/v20.11.0/installation/bin/node"),
            "",
        );
        write(home.join(".volta/tools/image/node/18.20.4/bin/node"), "");
        assert_eq!(
            labels(Lang::Node, &home),
            [
                "Node.js 22.13.1 (nvm)",
                "Node.js 20.11.0 (fnm)",
                "Node.js 18.20.4 (Volta)",
                "Node.js 9.11.2 (nvm)",
            ]
        );
        let found = detect_in(Lang::Node, &places(&home));
        assert_eq!(found[1].short_label(), "Node.js 20.11");
        // a folder without a version in its name: the header tells
        let own = home.join("nodejs");
        write(own.join("bin/node"), "");
        write(
            own.join("include/node/node_version.h"),
            "#define NODE_MAJOR_VERSION 24\n#define NODE_MINOR_VERSION 1\n#define NODE_PATCH_VERSION 0\n",
        );
        let t = at(Lang::Node, &own, "system").unwrap();
        assert_eq!(t.version.as_deref(), Some("24.1.0"));
        // Windows: node.exe in the folder itself
        let win = home.join("v16.2.0");
        write(win.join("node.exe"), "");
        let t = at(Lang::Node, &win, "nvm").unwrap();
        assert_eq!(
            (t.bin_dir(), t.label()),
            (win, "Node.js 16.2.0 (nvm)".into())
        );
        std::fs::remove_dir_all(&home).ok();
    }

    #[test]
    fn finds_rust_go_and_java_versions() {
        let home = temp("others");
        let rust = home.join(".rustup/toolchains");
        for t in [
            "stable-x86_64-unknown-linux-gnu",
            "1.79.0-aarch64-apple-darwin",
            "nightly-2026-11-02-x86_64-pc-windows-msvc",
        ] {
            write(rust.join(t).join("bin/rustc"), "");
        }
        write(
            rust.join("stable-x86_64-unknown-linux-gnu/lib/rustlib/multirust-channel-manifest.toml"),
            "[pkg.cargo]\nversion = \"0.92.0 (x)\"\n[pkg.rustc]\nversion = \"1.91.0 (f8297e351 2025-10-28)\"\n",
        );
        let found = detect_in(Lang::Rust, &places(&home));
        let all: Vec<_> = found.iter().map(|t| (t.label(), t.short_label())).collect();
        let text = |a: &str, b: &str| (a.to_string(), b.to_string());
        assert_eq!(
            all,
            [
                text("Rust 1.91.0 (stable)", "Rust 1.91"),
                text("Rust 1.79.0", "Rust 1.79"),
                text("Rust (nightly-2026-11-02)", "Rust nightly-2026-11-02"),
            ]
        );
        write(home.join("sdk/go1.22.3/bin/go"), "");
        write(home.join("sdk/go1.22.3/VERSION"), "go1.22.3\ntime 2024\n");
        write(
            home.join("go/pkg/mod/golang.org/toolchain@v0.0.1-go1.24.0.linux-amd64/bin/go"),
            "",
        );
        write(
            home.join("go/pkg/mod/golang.org/toolchain@v0.0.1-go1.24.0.linux-amd64/VERSION"),
            "go1.24.0",
        );
        assert_eq!(
            labels(Lang::Go, &home),
            ["Go 1.24.0 (downloaded by Go)", "Go 1.22.3 (Go SDK)"]
        );
        write(
            home.join(".sdkman/candidates/java/17.0.9-tem/bin/javac"),
            "",
        );
        write(
            home.join(".sdkman/candidates/java/17.0.9-tem/release"),
            "IMPLEMENTOR=\"Eclipse Adoptium\"\nJAVA_VERSION=\"17.0.9\"\n",
        );
        write(home.join(".jdks/corretto-1.8.0_392/bin/javac"), "");
        // only a runtime
        write(home.join(".jdks/jre-21/bin/java"), "");
        assert_eq!(
            labels(Lang::Java, &home),
            ["Java 17.0.9 (Eclipse Adoptium)", "Java 1.8.0 (JDK)"]
        );
        std::fs::remove_dir_all(&home).ok();
    }

    fn installed(lang: Lang, versions: &[&str]) -> Vec<Toolchain> {
        let one = |v: &&str| Toolchain {
            lang,
            home: PathBuf::from("/x").join(v),
            version: version_in(v),
            source: "x".into(),
        };
        versions.iter().map(one).collect()
    }

    #[test]
    fn projects_ask_for_versions() {
        let root = temp("pins");
        let sub = root.join("packages/a");
        std::fs::create_dir_all(&sub).unwrap();
        let of = |lang| pin_in(lang, &root).map(|p| (p.file, p.version));
        let some = |f: &str, v: &str| Some((f.to_string(), v.to_string()));
        write(
            root.join("mise.toml"),
            "[env]\nnode = \"1\"\n[tools]\nnode = \"20\"\n",
        );
        assert_eq!(of(Lang::Node), some("mise.toml", "20"));
        write(
            root.join(".tool-versions"),
            "nodejs 21.1.0\ngolang 1.22.3\n",
        );
        assert_eq!(of(Lang::Node), some(".tool-versions", "21.1.0"));
        assert_eq!(of(Lang::Go), some(".tool-versions", "1.22.3"));
        write(
            root.join("package.json"),
            "{\"volta\": {\"node\": \"18.1.0\"}}",
        );
        assert_eq!(of(Lang::Node), some("package.json", "18.1.0"));
        write(root.join(".nvmrc"), "# ours\nv22\n");
        assert_eq!(of(Lang::Node), some(".nvmrc", "v22"));
        write(root.join(".sdkmanrc"), "# x\njava=17.0.9-tem\n");
        assert_eq!(of(Lang::Java), some(".sdkmanrc", "17.0.9-tem"));
        // a folder above counts
        assert_eq!(pin(Lang::Node, &sub).unwrap().file, ".nvmrc");
        assert_eq!(pin(Lang::Rust, &sub), None);
        std::fs::remove_dir_all(&root).ok();

        let node = installed(Lang::Node, &["23.1.0", "22.13.1", "22.2.0", "20.1.0"]);
        let get = |found: &[Toolchain], v: &str| {
            let pin = Pin {
                file: ".x".into(),
                version: v.into(),
            };
            pinned(&pin, found).map(|t| file_name(&t.home))
        };
        assert_eq!(get(&node, "v22").as_deref(), Some("22.13.1"));
        assert_eq!(get(&node, "22.2").as_deref(), Some("22.2.0"));
        assert_eq!(get(&node, "2"), None);
        assert_eq!(get(&node, "lts/iron").as_deref(), Some("20.1.0"));
        assert_eq!(get(&node, "lts/*").as_deref(), Some("22.13.1"));
        assert_eq!(get(&node, "node").as_deref(), Some("23.1.0"));
        assert_eq!(get(&node, "18"), None);
        let java = installed(
            Lang::Java,
            &["21.0.1-tem", "17.0.9-tem", "17.0.9-zulu", "1.8.0"],
        );
        assert_eq!(get(&java, "17.0.9-zulu").as_deref(), Some("17.0.9-zulu"));
        assert_eq!(get(&java, "17").as_deref(), Some("17.0.9-tem"));
        assert_eq!(get(&java, "8").as_deref(), Some("1.8.0"));
        assert_eq!(get(&java, "temurin-21").as_deref(), Some("21.0.1-tem"));
    }

    fn server(id: &str, settings: Option<Value>) -> Resolved {
        Resolved {
            id: id.into(),
            launch: Launch::Tcp(1),
            root_markers: vec![],
            initialization_options: None,
            settings,
            addon: false,
            requires_marker: false,
            env: vec![("PATH".into(), "/old".into())],
            found: None,
        }
    }

    #[test]
    fn servers_get_the_toolchain() {
        let go = &installed(Lang::Go, &["1.22.3"])[0];
        let mut r = server("gopls", None);
        apply(&mut r, go);
        let home = go.home.to_string_lossy().into_owned();
        assert!(r.env.contains(&("GOROOT".into(), home)));
        let dirs: Vec<PathBuf> = std::env::split_paths(&path_of(&r.env).unwrap()).collect();
        assert_eq!(dirs, [go.home.join("bin"), PathBuf::from("/old")]);

        let java = &installed(Lang::Java, &["17.0.9"])[0];
        let own = json!({"java": {"configuration": {"runtimes": [
            {"name": "JavaSE-21", "path": "/21", "default": true},
            {"name": "JavaSE-17", "path": "/17"},
        ]}, "format": {"enabled": false}}});
        let mut r = server("jdtls", Some(own));
        apply(&mut r, java);
        // jdtls itself goes on with its own Java
        assert_eq!(r.env.len(), 1);
        let s = &r.settings.unwrap()["java"];
        assert_eq!(s["format"]["enabled"], false);
        assert_eq!(
            s["configuration"]["runtimes"],
            json!([
                {"name": "JavaSE-21", "path": "/21"},
                {"name": "JavaSE-17", "path": java.home, "default": true},
            ])
        );

        // a server of another language is left alone
        let mut r = server("gopls", None);
        apply(&mut r, java);
        assert_eq!(r, server("gopls", None));
    }

    #[test]
    fn the_nearest_project_counts() {
        let go = |v: &str| installed(Lang::Go, &[v]).remove(0);
        let node = installed(Lang::Node, &["22.1.0"]).remove(0);
        let chosen = vec![
            (PathBuf::from("/p"), go("1.22")),
            (PathBuf::from("/p"), node),
            (PathBuf::from("/p/sub"), go("1.23")),
            (PathBuf::from("/q/deep"), go("1.24")),
        ];
        let get = |root: &str| {
            for_root(&chosen, Lang::Go, Path::new(root)).and_then(|t| t.version.clone())
        };
        assert_eq!(get("/p").as_deref(), Some("1.22"));
        assert_eq!(get("/p/sub/x").as_deref(), Some("1.23"));
        assert_eq!(get("/q").as_deref(), Some("1.24"));
        assert_eq!(get("/r"), None);
        let dir = Path::new("/p/sub/x");
        assert_eq!(project_of(&chosen, Lang::Node, dir), Some(Path::new("/p")));
        assert_eq!(project_of(&chosen, Lang::Java, dir), None);
    }
}
