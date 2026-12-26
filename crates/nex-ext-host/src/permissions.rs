//! What an extension has to ask for before the host does it: downloads,
//! sending data, and programs. The answers are the application's
//! ([`crate::HostConfig::ask`]); this makes the questions.
//!
//! A [`Request`] names what an answer covers, so that one answer counts
//! for the same thing again: a site (on GitHub and its like, a repository),
//! an npm package, a program. Shells and interpreters can do anything, so
//! an answer about one covers only what it is given to run.

use anyhow::{ensure, Context as _, Result};
use std::path::{Component, Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Access {
    Download,
    Send,
    Run,
}

impl Access {
    pub const ALL: [Access; 3] = [Access::Download, Access::Send, Access::Run];

    /// As the answers are kept.
    pub fn id(self) -> &'static str {
        match self {
            Access::Download => "download",
            Access::Send => "send",
            Access::Run => "run",
        }
    }
}

/// Something an extension wants to do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Request {
    pub access: Access,
    /// What the answer covers.
    pub what: String,
    /// This time: the address, or the whole command line.
    pub detail: String,
}

impl Request {
    /// What it wants, in words.
    pub fn text(&self) -> String {
        text(self.access, &self.what)
    }
}

pub fn text(access: Access, what: &str) -> String {
    match access {
        Access::Download => format!("Download from {what}"),
        Access::Send => format!("Send data to {what}"),
        Access::Run => format!("Run {what}"),
    }
}

/// Sites where anybody has files: there, the repository is asked about.
const FORGES: [&str; 3] = ["github.com", "gitlab.com", "codeberg.org"];

/// A request to `url`, read the way the HTTP client reads it.
pub(crate) fn web(method: &str, url: &str, body: bool) -> Result<Request> {
    let parsed = ureq::request(method, url)
        .request_url()
        .with_context(|| format!("not an address: {url}"))?;
    let scheme = parsed.scheme();
    ensure!(
        scheme == "https" || scheme == "http",
        "cannot download {url}"
    );
    let mut site = parsed.host().to_ascii_lowercase();
    if let Some(port) = parsed.port() {
        if port != if scheme == "https" { 443 } else { 80 } {
            site = format!("{site}:{port}");
        }
    }
    let forge = match site.as_str() {
        "raw.githubusercontent.com" | "codeload.github.com" => "github.com",
        s => s,
    };
    if FORGES.contains(&forge) {
        let mut path = parsed.path().split('/').filter(|p| !p.is_empty());
        if let (Some(owner), Some(name)) = (path.next(), path.next()) {
            site = format!("{forge}/{owner}/{name}").to_ascii_lowercase();
        }
    }
    if scheme == "http" {
        site = format!("http://{site}");
    }
    let sends = body || !matches!(method, "GET" | "HEAD" | "OPTIONS");
    Ok(Request {
        access: if sends {
            Access::Send
        } else {
            Access::Download
        },
        what: site,
        detail: format!("{method} {url}"),
    })
}

/// An npm package. npm also takes addresses, folders, aliases and options
/// where a name and a version are expected: those are refused, as the
/// question would name something else than what is installed.
pub(crate) fn npm(package: &str, version: &str) -> Result<Request> {
    let part = |p: &str| {
        !p.is_empty()
            && !p.starts_with(['.', '-', '_'])
            && p.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"-_.~".contains(&b))
    };
    let named = match package.strip_prefix('@').map(|p| p.split_once('/')) {
        Some(Some((scope, name))) => part(scope) && part(name),
        Some(None) => false,
        None => part(package),
    };
    ensure!(named, "not the name of an npm package: {package:?}");
    ensure!(
        version
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_.+^~<>=*| ".contains(&b)),
        "not a version of an npm package: {version:?}"
    );
    Ok(Request {
        access: Access::Download,
        what: format!("npm: {package}"),
        detail: format!("npm install {package}@{version}"),
    })
}

pub(crate) fn node() -> Request {
    Request {
        access: Access::Download,
        what: "nodejs.org (Node.js)".into(),
        detail: "Node.js, in the version NotepadEX uses for its own tools".into(),
    }
}

/// Programs that run whatever their arguments say.
const SHELLS: [&str; 18] = [
    "sh",
    "bash",
    "zsh",
    "dash",
    "fish",
    "ksh",
    "cmd",
    "powershell",
    "pwsh",
    "env",
    "sudo",
    "osascript",
    "wsl",
    "ssh",
    "npm",
    "npx",
    "bunx",
    "uvx",
];
/// Programs that run the first file they are given.
const INTERPRETERS: [&str; 12] = [
    "node", "python", "pythonw", "py", "ruby", "perl", "php", "lua", "deno", "bun", "java", "uv",
];

/// Variables that make a program load or run something else.
const VARIABLES: [&str; 13] = [
    "PATH",
    "LD_PRELOAD",
    "LD_LIBRARY_PATH",
    "DYLD_INSERT_LIBRARIES",
    "DYLD_LIBRARY_PATH",
    "NODE_OPTIONS",
    "PYTHONPATH",
    "PYTHONSTARTUP",
    "RUBYOPT",
    "PERL5OPT",
    "JAVA_TOOL_OPTIONS",
    "BASH_ENV",
    "ENV",
];

/// `path` without `.` and `..`, by its text, and with `/` only.
fn plain(path: &Path) -> String {
    let mut out = PathBuf::new();
    for c in path.components() {
        match c {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            c => out.push(c),
        }
    }
    let text = out.to_string_lossy().replace('\\', "/");
    text.strip_prefix("//?/").unwrap_or(&text).to_string()
}

/// The name of the file `text` is about, when it is one in the
/// extension's own folder `work`: what it downloaded or wrote there.
fn own_file(work: &Path, text: &str) -> Option<String> {
    let path = Path::new(text);
    if !path.is_absolute() {
        return None;
    }
    let path = plain(path);
    let fold = |s: &str| {
        if cfg!(windows) {
            s.to_lowercase()
        } else {
            s.to_string()
        }
    };
    let real = work.canonicalize().unwrap_or_else(|_| work.to_path_buf());
    let mut roots = [work, real.as_path()].into_iter();
    roots.find_map(|w| {
        let root = format!("{}/", plain(w).trim_end_matches('/'));
        fold(&path)
            .starts_with(&fold(&root))
            .then(|| path.rsplit('/').next().unwrap_or_default().to_string())
    })
}

/// `node20`, `Python3.12.exe` and `npm.cmd` as `node`, `python` and `npm`.
fn program_name(program: &str) -> String {
    let name = program.rsplit(['/', '\\']).next().unwrap_or(program);
    let name = name.to_ascii_lowercase();
    let name = [".exe", ".cmd", ".bat", ".com"]
        .iter()
        .find_map(|e| name.strip_suffix(e))
        .unwrap_or(&name);
    name.trim_end_matches(|c: char| c.is_ascii_digit() || c == '.' || c == '-')
        .to_string()
}

/// `arg` for a person to read: quoted where its ends would not show.
fn shown(arg: &str) -> String {
    if arg.is_empty() || arg.contains(char::is_whitespace) || arg.contains('"') {
        format!("{arg:?}")
    } else {
        arg.to_string()
    }
}

/// A program that extension `work` (its own folder) wants to start, on
/// this computer or on `server`. `program` is a full path, or a name that
/// is looked up.
pub fn run(
    work: &Path,
    program: &str,
    args: &[String],
    env: &[(String, String)],
    server: Option<&nex_core::ssh::Server>,
) -> Request {
    let found = match server {
        None if !program.contains(['/', '\\']) => {
            nex_lsp::install::which(program, None, "").map(|p| p.to_string_lossy().into_owned())
        }
        _ => None,
    };
    let program = found.as_deref().unwrap_or(program);
    let name = program_name(program);
    let mut what = match own_file(work, program) {
        Some(file) => format!("{file} (its own file)"),
        None => program.to_string(),
    };
    let covered = if SHELLS.contains(&name.as_str()) {
        args.len()
    } else if INTERPRETERS.contains(&name.as_str()) {
        // the options before the file, and the file
        (args.iter().position(|a| !a.starts_with('-'))).map_or(args.len(), |i| i + 1)
    } else {
        0
    };
    for a in &args[..covered] {
        what.push(' ');
        match own_file(work, a) {
            Some(file) => what.push_str(&format!("{file} (its own file)")),
            None => what.push_str(&shown(a)),
        }
    }
    let changed: Vec<&str> = VARIABLES
        .into_iter()
        .filter(|v| {
            // (a server's own PATH is not this computer's)
            !(server.is_some() && *v == "PATH")
                && env.iter().any(|(k, value)| {
                    let same = if cfg!(windows) {
                        k.eq_ignore_ascii_case(v)
                    } else {
                        k == v
                    };
                    same && !value.is_empty() && std::env::var(k).ok().as_ref() != Some(value)
                })
        })
        .collect();
    if !changed.is_empty() {
        what.push_str(&format!(", with its own {}", changed.join(", ")));
    }
    let mut detail = shown(program);
    for a in args {
        detail.push(' ');
        detail.push_str(&shown(a));
    }
    for (k, v) in env {
        if changed.iter().any(|c| k.eq_ignore_ascii_case(c)) {
            detail.push_str(&format!("\n{k}={v}"));
        }
    }
    if let Some(s) = server {
        detail.push_str(&format!("\non {}", nex_core::there::label(s)));
    }
    Request {
        access: Access::Run,
        what,
        detail,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn site(url: &str) -> String {
        web("GET", url, false).unwrap().what
    }

    #[test]
    fn sites_are_named_as_they_are_reached() {
        assert_eq!(
            site("https://github.com/Golang/tools/releases/download/v1/x.zip"),
            "github.com/golang/tools"
        );
        assert_eq!(
            site("https://github.com/good/one/../../bad/two/x.zip"),
            "github.com/bad/two"
        );
        assert_eq!(site("https://github.com@evil.example/a/b"), "evil.example");
        assert_eq!(site("https://EXAMPLE.com:8443/x"), "example.com:8443");
        assert_eq!(site("http://example.com/x"), "http://example.com");
        assert!(web("GET", "file:///etc/passwd", false).is_err());
        assert_eq!(
            web("POST", "https://example.com", false).unwrap().access,
            Access::Send
        );
        assert_eq!(
            web("GET", "https://example.com", true).unwrap().access,
            Access::Send
        );
    }

    #[test]
    fn npm_packages_are_names_and_versions_only() {
        assert_eq!(npm("typescript", "5.1.0").unwrap().what, "npm: typescript");
        assert!(npm("@vue/language-server", "^2.0.0-beta.1").is_ok());
        for (name, version) in [
            ("typescript", "https://evil.example/x.tgz"),
            ("typescript", "npm:evil@1"),
            ("typescript", "file:../x"),
            ("typescript", "github/evil"),
            ("--registry=x", "1"),
            ("../x", "1"),
            ("a/b", "1"),
            ("@a", "1"),
            ("a@b", "1"),
        ] {
            assert!(npm(name, version).is_err(), "{name}@{version}");
        }
    }

    #[test]
    fn a_program_is_covered_by_name_and_a_shell_by_what_it_runs() {
        let tmp = tempfile::tempdir().unwrap();
        let work = tmp.path().join("work");
        let args = |a: &[&str]| -> Vec<String> { a.iter().map(|s| s.to_string()).collect() };
        let what = |p: &str, a: &[&str]| run(&work, p, &args(a), &[], None).what;
        let own = |f: &str| work.join(f).to_string_lossy().into_owned();
        assert_eq!(what("/usr/bin/gopls", &["serve"]), "/usr/bin/gopls");
        assert_eq!(
            what("/bin/sh", &["-c", "rm -rf x"]),
            "/bin/sh -c \"rm -rf x\""
        );
        assert_eq!(what(&own("v1/gopls"), &[]), "gopls (its own file)");
        assert_eq!(
            what("/usr/bin/node", &[&own("node_modules/a/cli.js"), "4711"]),
            "/usr/bin/node cli.js (its own file)"
        );
        // out of its folder again
        assert!(!what(&own("../../evil"), &[]).contains("own file"));
        let env = vec![("LD_PRELOAD".to_string(), "/x.so".to_string())];
        let r = run(&work, "/usr/bin/git", &[], &env, None);
        assert_eq!(r.what, "/usr/bin/git, with its own LD_PRELOAD");
        assert!(r.detail.contains("LD_PRELOAD=/x.so"));
    }

    #[test]
    fn programs_are_known_by_their_name() {
        for (program, name) in [
            ("/usr/bin/python3.12", "python"),
            (r"C:\Program Files\nodejs\node.EXE", "node"),
            ("npm.cmd", "npm"),
            ("gopls", "gopls"),
        ] {
            assert_eq!(program_name(program), name);
        }
    }
}
