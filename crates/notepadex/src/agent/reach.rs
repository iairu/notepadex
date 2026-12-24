//! What the built-in agent may look at by itself: the project and the open
//! documents. A file outside of them, and one that may hold passwords or
//! keys, waits for the user's Allow, in every profile and whatever "Always
//! Allow" says: what a tool reads goes to the model, which may be on
//! somebody else's computer.
//!
//! Files with secrets are told by their names ([`secret`]). Those inside other
//! files are hidden ([`super::hide`]).
//! External agents and MCP servers are programs of their own, with their
//! own rules.

use super::tools;
use crate::app::App;
use nex_core::fs;
use serde_json::Value;
use std::path::{Component, Path, PathBuf};
use std::sync::OnceLock;

/// Why a call asks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Why {
    /// Not in the project, and not open.
    Outside,
    /// It may hold passwords or keys.
    Secret,
}

impl Why {
    /// What the card says before the path.
    pub fn text(self) -> &'static str {
        match self {
            Why::Outside => "Outside the project:",
            Why::Secret => "May hold passwords or keys:",
        }
    }
}

/// A file or folder a call has to ask for: where it really is.
pub type Reason = (Why, PathBuf);

// ----- secrets -------------------------------------------------------------------

const SECRET_EXTS: &[&str] = &[
    "pem", "key", "p8", "p12", "pfx", "kdb", "kdbx", "keystore", "jks", "ppk", "asc", "gpg", "age",
    "ovpn", "keytab", "tfvars", "tfstate", "env",
];
const SECRET_NAMES: &[&str] = &[
    ".envrc",
    "id_rsa",
    "id_dsa",
    "id_ecdsa",
    "id_ed25519",
    "id_ecdsa_sk",
    "id_ed25519_sk",
    "credentials",
    ".credentials",
    ".git-credentials",
    ".netrc",
    "_netrc",
    ".npmrc",
    ".yarnrc.yml",
    ".pypirc",
    ".pgpass",
    "pgpass.conf",
    ".my.cnf",
    ".htpasswd",
    ".dockercfg",
    ".s3cfg",
    ".boto",
    ".vault-token",
    ".terraformrc",
    "kubeconfig",
    "wp-config.php",
    "logins.json",
    // NotepadEX's own, where the system has no credential store
    "apikeys.json",
    "mcp-key",
    ".bash_history",
    ".zsh_history",
    ".python_history",
    ".psql_history",
    ".mysql_history",
    "consolehost_history.txt",
];
/// `secrets.json`, `credentials.yml` and the like: not `secrets.rs`.
const SECRET_STEMS: &[&str] = &["secret", "secrets", "credential", "credentials"];
const DATA_EXTS: &[&str] = &[
    "json",
    "yaml",
    "yml",
    "toml",
    "ini",
    "cfg",
    "conf",
    "xml",
    "txt",
    "properties",
    "enc",
];
/// Folders whose every file counts.
const SECRET_DIRS: &[&str] = &[
    ".ssh",
    ".aws",
    ".azure",
    ".gnupg",
    ".kube",
    ".password-store",
    "gcloud",
];
/// `.env.example` and the like show the names alone.
const SAMPLES: &[&str] = &[
    "example", "sample", "template", "tmpl", "dist", "defaults", "schema",
];

/// A name as the system finds the file: Windows takes `.ENV`, `.env.` and
/// `.env::$DATA` for `.env`.
fn tidy_name(name: &str) -> String {
    let name = name.split(':').next().unwrap_or_default();
    name.trim_end_matches(['.', ' ']).to_lowercase()
}

/// Whether a file of this name may hold passwords or keys.
pub fn secret_name(name: &str) -> bool {
    let name = tidy_name(name);
    let (stem, ext) = name.rsplit_once('.').unwrap_or((&name, ""));
    if SAMPLES.contains(&ext) {
        return false;
    }
    name == ".env"
        || name.starts_with(".env.")
        || SECRET_EXTS.contains(&ext)
        || SECRET_NAMES.contains(&name.as_str())
        || SECRET_STEMS.contains(&stem.trim_start_matches('.')) && DATA_EXTS.contains(&ext)
        || ext == "json"
            && (stem.starts_with("service-account") || stem.starts_with("service_account"))
}

/// Whether the file or folder may hold passwords or keys, by its name and
/// the folders it is in.
pub fn secret(path: &Path) -> bool {
    let names: Vec<String> = path
        .components()
        .filter_map(|c| match c {
            Component::Normal(n) => Some(tidy_name(&n.to_string_lossy())),
            _ => None,
        })
        .collect();
    let Some(last) = names.last() else {
        return false;
    };
    let under = |dir: &str| names.iter().any(|n| n == dir);
    secret_name(last)
        || SECRET_DIRS.iter().any(|d| under(d))
        // an address with a password in it, a sign-in to a registry
        || under(".git") && last.starts_with("config")
        || under(".docker") && last == "config.json"
}

// ----- places --------------------------------------------------------------------

/// A path on another computer (`\\server\share`), with `/`; none for a
/// drive. Only looking at one makes Windows sign in there.
pub fn network(path: &Path) -> Option<String> {
    let s = path.to_string_lossy().replace('\\', "/").to_lowercase();
    let rest = s.strip_prefix("//")?;
    match rest.strip_prefix("?/") {
        Some(rest) => match rest.strip_prefix("unc/") {
            Some(rest) => Some(rest.to_string()),
            // \\?\C:\…
            None if rest.as_bytes().get(1) == Some(&b':') => None,
            None => Some(rest.to_string()),
        },
        None => Some(rest.to_string()),
    }
}

/// On another computer, in none of the `known` folders and files: not to
/// be touched before the user allows it.
pub fn far<'a>(known: impl IntoIterator<Item = &'a Path>, path: &Path) -> bool {
    let Some(p) = network(path) else {
        return false;
    };
    let within = |root: &Path| {
        network(root).is_some_and(|r| {
            let r = r.trim_end_matches('/');
            p.strip_prefix(r)
                .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
        })
    };
    p.split('/').any(|part| part == "..") || !known.into_iter().any(within)
}

/// Where a path leads, through links and `..`; what does not exist yet, in
/// the folder that does. `None` when that cannot be told.
fn real(path: &Path) -> Option<PathBuf> {
    if crate::platform::IS_WEB {
        // (no links there)
        return fs::canonicalize(path).ok();
    }
    super::copies::real(path)
}

/// The home folder, a folder it is in, or a whole drive: a file opened
/// there does not make all of it the project.
pub fn too_wide(dir: &Path) -> bool {
    static HOME: OnceLock<Option<PathBuf>> = OnceLock::new();
    let home = HOME.get_or_init(|| {
        let var = if cfg!(windows) { "USERPROFILE" } else { "HOME" };
        let home = std::env::var_os(var).filter(|v| !v.is_empty())?;
        fs::canonicalize(Path::new(&home)).ok()
    });
    dir.parent().is_none() || home.as_ref().is_some_and(|h| h.starts_with(dir))
}

/// The first place outside `areas`, or secret, that a link in the folder
/// `dir` leads to: copying the folder would bring it into the project.
fn led_out(areas: &[PathBuf], dir: &Path) -> Option<Reason> {
    let mut seen = std::collections::HashSet::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(dir) = stack.pop() {
        if !seen.insert(dir.clone()) {
            continue;
        }
        for e in fs::list(&dir).unwrap_or_default() {
            if !e.link {
                if e.dir {
                    stack.push(e.path);
                }
                continue;
            }
            // (one that leads nowhere is not copied)
            let Ok(to) = fs::canonicalize(&e.path) else {
                continue;
            };
            if !areas.iter().any(|a| to.starts_with(a)) {
                return Some((Why::Outside, to));
            }
            if secret(&to) {
                return Some((Why::Secret, to));
            }
            if e.dir {
                stack.push(to);
            }
        }
    }
    None
}

// ----- calls ---------------------------------------------------------------------

/// The tools that work on an open document, the active one by default.
const ON_DOCUMENTS: &[&str] = &[
    "read_document",
    "get_selection",
    "replace_text",
    "insert_text",
    "replace_selection",
    "set_document_text",
    "save_document",
];

/// Whether an open document is held back until the user allows it.
pub fn holds(app: &App, tab: &crate::app::Tab) -> bool {
    tab.doc
        .path
        .as_ref()
        .is_some_and(|p| secret(p) && !app.agent.thread.granted.contains(p))
}

/// What a call of one of the agent's own tools has to ask for; empty when
/// it stays in the project and the open documents, and reads no secrets.
pub fn check(app: &App, name: &str, args: &Value) -> Vec<Reason> {
    let mut out: Vec<Reason> = Vec::new();
    let named = args.get("document").is_some_and(|v| !v.is_null());
    if ON_DOCUMENTS.contains(&name) || name == "search" && named {
        let tab = crate::mcp::tools::document(app, args)
            .ok()
            .and_then(|i| app.tabs.get(i));
        if let Some(t) = tab.filter(|t| holds(app, t)) {
            out.extend(t.doc.path.clone().map(|p| (Why::Secret, p)));
        }
    }
    let roots = tools::roots(app);
    let project = tools::project_roots(app);
    let open = || app.tabs.iter().filter_map(|t| t.doc.path.as_deref());
    let mut areas: Option<Vec<PathBuf>> = None;
    for key in ["path", "source_path", "destination_path"] {
        let given = args.get(key).and_then(Value::as_str).unwrap_or_default();
        if given.trim().is_empty() {
            continue;
        }
        let path = tools::resolve(&roots, given).or_else(|e| match name {
            "create_file" => crate::mcp::tools::resolve_path(app, given),
            _ => Err(e),
        });
        // (the tool says what is wrong with it)
        let Ok(path) = path else { continue };
        let known = roots.iter().chain(&project).map(PathBuf::as_path);
        if far(known.chain(open()), &path) {
            if !app.agent.thread.granted.contains(&path) {
                out.push((Why::Outside, path));
            }
            continue;
        }
        let areas = areas.get_or_insert_with(|| {
            roots
                .iter()
                .chain(&project)
                .filter_map(|r| real(r))
                .collect()
        });
        let to = real(&path);
        let place = to.clone().unwrap_or_else(|| path.clone());
        if app.agent.thread.granted.contains(&place) {
            continue;
        }
        let inside = to.as_ref().is_some_and(|to| {
            areas.iter().any(|a| to.starts_with(a)) || open().any(|p| p == to.as_path())
        });
        // under another name the files of .git would not be known any more
        let renames = matches!(name, "copy_path" | "move_path");
        let git = |p: &Path| p.components().any(|c| c.as_os_str() == ".git");
        if !inside {
            out.push((Why::Outside, place));
        } else if secret(&path) || secret(&place) || renames && git(&place) {
            out.push((Why::Secret, place));
        } else if name == "copy_path" && key == "source_path" && fs::is_dir(&place) {
            out.extend(led_out(areas, &place));
        }
    }
    out
}

/// Whether a rules file may be given to the model without asking: a link
/// in a downloaded project could lead to any file.
pub fn is_projects_own(root: &Path, file: &Path) -> bool {
    match (real(root), real(file)) {
        (Some(root), Some(file)) => file.starts_with(root) && !secret(&file),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn secrets_are_known_by_name() {
        for p in [
            "/w/app/.env",
            "/w/app/.env.local",
            "/w/app/.ENV.",
            "/w/app/.env::$DATA",
            "/w/app/prod.env",
            "/w/app/server.pem",
            "/w/app/config/secrets.yml",
            "/w/app/credentials.json",
            "/home/me/.ssh/config",
            "/home/me/.aws/anything",
            "/w/app/.git/config",
            "/home/me/.docker/config.json",
            "/w/app/service-account-prod.json",
        ] {
            assert!(secret(Path::new(p)), "{p}");
        }
        for p in [
            "/w/app/.env.example",
            "/w/app/src/secrets.rs",
            "/w/app/environment.ts",
            "/w/app/config.json",
            "/w/app/.git/HEAD",
            "/w/app/.docker/Dockerfile",
            "/w/app/keyboard.rs",
        ] {
            assert!(!secret(Path::new(p)), "{p}");
        }
    }

    #[test]
    fn other_computers_are_known_by_their_paths() {
        let far = |root: &str, p: &str| far([Path::new(root)], Path::new(p));
        assert!(far(r"C:\app", r"\\evil\share\a.txt"));
        assert!(far(r"C:\app", "//evil/share/a.txt"));
        assert!(far(r"C:\app", r"\\?\UNC\evil\share\a.txt"));
        assert!(!far(r"C:\app", r"\\?\C:\app\a.txt"));
        assert!(!far(r"C:\app", r"D:\a.txt"));
        assert!(!far(r"\\srv\app", r"\\?\UNC\SRV\app\a.txt"));
        assert!(far(r"\\srv\app", r"\\srv\app2\a.txt"));
        assert!(far(r"\\srv\app", r"\\srv\app\..\other"));
    }

    #[cfg(unix)]
    #[test]
    fn links_do_not_lead_out() {
        let dir = std::env::temp_dir().join(format!("nex-reach-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let (app, other) = (dir.join("app"), dir.join("other"));
        std::fs::create_dir_all(app.join("src")).unwrap();
        std::fs::create_dir_all(&other).unwrap();
        std::fs::write(other.join("notes.txt"), "x").unwrap();
        std::fs::write(app.join("CLAUDE.md"), "x").unwrap();
        let areas = [real(&app).unwrap()];
        assert_eq!(led_out(&areas, &areas[0]), None);
        std::os::unix::fs::symlink(other.join("notes.txt"), app.join("AGENTS.md")).unwrap();
        std::os::unix::fs::symlink(&other, app.join("src/up")).unwrap();
        assert!(!is_projects_own(&app, &app.join("AGENTS.md")));
        assert!(is_projects_own(&app, &app.join("CLAUDE.md")));
        assert!(!real(&app.join("src/up/new.txt"))
            .unwrap()
            .starts_with(&areas[0]));
        assert!(real(&app.join("src/new/new.txt"))
            .unwrap()
            .starts_with(&areas[0]));
        assert_eq!(real(&app.join("none/../../other")), None);
        assert!(led_out(&areas, &areas[0]).is_some());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
