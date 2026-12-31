//! Whether an agent that `npx` starts is being installed: npx says nothing
//! while it downloads the agent, so its cache is looked at
//! (`<npm's cache>/_npx/<hash of the packages>`). The file that npm writes
//! last there tells that everything is installed.

use super::acp::AgentSpec;
use sha2::{Digest, Sha512};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// How long npx may take to make the folder. Without one after that, the
/// agent comes from elsewhere, or npm has its cache in another place.
const STARTS: Duration = Duration::from_secs(20);
const EVERY: Duration = Duration::from_millis(300);

/// Watches the agent that was just started. The flag is on while it is being
/// installed; the watch ends when the flag is dropped. `None` when it is
/// not one of npx.
pub(super) fn watch(spec: &AgentSpec, cwd: &Path, ctx: &egui::Context) -> Option<Arc<AtomicBool>> {
    let packages = packages(&spec.command, &spec.args)?;
    let own = spec.env.clone();
    let var = move |name: &str| {
        let own = own.iter().find(|(k, _)| k.eq_ignore_ascii_case(name));
        own.map(|(_, v)| OsString::from(v))
            .or_else(|| std::env::var_os(name))
            .filter(|v| !v.is_empty())
    };
    let (program, cwd, ctx) = (spec.command.clone(), cwd.to_path_buf(), ctx.clone());
    let flag = Arc::new(AtomicBool::new(false));
    let shown = Arc::downgrade(&flag);
    std::thread::spawn(move || {
        let Some(cache) = cache(&var) else {
            return;
        };
        if elsewhere(&packages, &program, &cwd, &var) {
            return;
        }
        let dir = cache.join("_npx").join(folder(&packages));
        let started = Instant::now();
        loop {
            let now = installing(&dir, started.elapsed());
            let Some(flag) = shown.upgrade() else {
                return;
            };
            if flag.swap(now == Some(true), Ordering::Relaxed) != (now == Some(true)) {
                ctx.request_repaint();
            }
            drop(flag);
            if now.is_none() {
                return;
            }
            std::thread::sleep(EVERY);
        }
    });
    Some(flag)
}

/// `None` once it is installed.
fn installing(dir: &Path, since: Duration) -> Option<bool> {
    if dir.join("node_modules/.package-lock.json").is_file() {
        return None;
    }
    Some(since < STARTS || dir.is_dir())
}

/// The packages that a command line of `npx` needs.
fn packages(command: &str, args: &[String]) -> Option<Vec<String>> {
    let file = command.rsplit(['/', '\\']).next()?.to_ascii_lowercase();
    if !matches!(file.as_str(), "npx" | "npx.cmd" | "npx.exe") {
        return None;
    }
    let mut named = Vec::new();
    let mut args = args.iter();
    while let Some(a) = args.next() {
        if a == "-p" || a == "--package" {
            named.extend(args.next().cloned());
        } else if let Some(p) = a.strip_prefix("--package=") {
            named.push(p.to_string());
        } else if !a.starts_with('-') {
            // (the program to run, which is the package when none is named)
            if named.is_empty() {
                named.push(a.clone());
            }
            break;
        }
    }
    named.sort();
    (!named.is_empty()).then_some(named)
}

/// The name of npx's folder for them.
fn folder(packages: &[String]) -> String {
    let hash = Sha512::digest(packages.join("\n").as_bytes());
    hash.iter().take(8).map(|b| format!("{b:02x}")).collect()
}

type Var<'a> = &'a dyn Fn(&str) -> Option<OsString>;

/// npm's cache: from the variable, `.npmrc`, or where it is by itself.
fn cache(var: Var) -> Option<PathBuf> {
    if let Some(dir) = var("npm_config_cache").or_else(|| var("NPM_CONFIG_CACHE")) {
        return Some(dir.into());
    }
    let home = PathBuf::from(var(if cfg!(windows) { "USERPROFILE" } else { "HOME" })?);
    let text = std::fs::read_to_string(home.join(".npmrc")).unwrap_or_default();
    if let Some(dir) = cache_in(&text) {
        return Some(match dir.strip_prefix("~/") {
            Some(rest) => home.join(rest),
            None => dir.into(),
        });
    }
    if cfg!(windows) {
        let local = var("LOCALAPPDATA").map(PathBuf::from);
        return Some(local.unwrap_or(home).join("npm-cache"));
    }
    Some(home.join(".npm"))
}

/// The `cache` of an `.npmrc`.
fn cache_in(text: &str) -> Option<String> {
    let mut values = text.lines().filter_map(|l| {
        let (key, value) = l.split_once('=')?;
        let value = value.trim().trim_matches('"');
        (key.trim() == "cache" && !value.is_empty()).then(|| value.to_string())
    });
    values.next_back()
}

/// Whether npx takes them from the project or from what is installed for
/// everything, and installs nothing.
fn elsewhere(packages: &[String], program: &str, cwd: &Path, var: Var) -> bool {
    let mut roots: Vec<PathBuf> = vec![cwd.join("node_modules")];
    if cfg!(windows) {
        roots.extend(var("APPDATA").map(|d| PathBuf::from(d).join("npm/node_modules")));
    }
    let found = PathBuf::from(super::rpc::find_program(program));
    if let Some(bin) = found.parent() {
        roots.push(bin.join("node_modules"));
        roots.push(bin.join("../lib/node_modules"));
    }
    let there = |p: &String| {
        roots
            .iter()
            .any(|r| r.join(p).join("package.json").is_file())
    };
    packages.iter().all(there)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn of(line: &str) -> Option<Vec<String>> {
        let v = super::super::rpc::split_command(line);
        packages(&v[0], &v[1..])
    }

    #[test]
    fn packages_of_a_command_line() {
        let one = |p: &str| Some(vec![p.to_string()]);
        assert_eq!(of("npx -y @x/agent-acp --flag y"), one("@x/agent-acp"));
        assert_eq!(of("/usr/bin/npx --package=a@1 -y run"), one("a@1"));
        assert_eq!(of("npx.cmd -p a run"), one("a"));
        assert_eq!(of("npx -y"), None);
        assert_eq!(of("gemini --acp"), None);
    }

    #[test]
    fn folder_is_the_one_npx_makes() {
        // (as npm 10.9 named it)
        let p = ["@zed-industries/codex-acp".to_string()];
        assert_eq!(folder(&p), "e3854e347c184741");
    }

    #[test]
    fn cache_of_npmrc() {
        let text = "registry=https://example.com\ncache = \"/data/npm\"\n;cache=/no\n";
        assert_eq!(cache_in(text).as_deref(), Some("/data/npm"));
        assert_eq!(cache_in("cache-min=10\n"), None);
    }

    #[test]
    fn installing_until_npm_is_done() {
        let dir = std::env::temp_dir().join(format!("nex-npx-{}", std::process::id()));
        let soon = Duration::ZERO;
        assert_eq!(installing(&dir, soon), Some(true));
        // npx made no folder: it installs nothing there
        assert_eq!(installing(&dir, STARTS), Some(false));
        std::fs::create_dir_all(dir.join("node_modules")).unwrap();
        assert_eq!(installing(&dir, STARTS), Some(true));
        std::fs::write(dir.join("node_modules/.package-lock.json"), "{}").unwrap();
        assert_eq!(installing(&dir, soon), None);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
