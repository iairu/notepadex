//! A shell in which somebody else types: a terminal that is shared with
//! others. Whoever is at the other end may try anything by hand, so its
//! fence is narrower than that of a project's code:
//!
//! * Of the user's files it opens the shared folder alone: not the
//!   repository around it, no caches, no settings of tools, no temporary
//!   files. It has a home folder of its own, and one for temporary files in
//!   it. Of the devices it opens those that every program needs, and its own
//!   terminal, not the others.
//! * Programs on this computer count as a site: they are closed unless the
//!   user allows `localhost`. Not so on Windows, which cannot close them.
//! * Sockets that are files are closed on Linux and macOS. Behind them are
//!   the desktop's services, Docker, databases and the keys of ssh-agent.
//!
//! It never runs with less than that.

use crate::places::{home, installed_in, of_windows, SECRETS, TOOL_VARIABLES};
use crate::rules::real;
use crate::{Access, Limits, Setup};
use crate::{Rules, Sites};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use Access::{Read, Write};

/// That others type in it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Guest {
    /// Names its home folder ([`Guest::home`]).
    pub id: String,
    /// The device of the terminal it runs in, which it may open.
    #[serde(default)]
    pub tty: Option<PathBuf>,
}

/// A home folder that was not used for this long is removed.
const OLD: Duration = Duration::from_secs(30 * 24 * 3600);
/// The file in it whose date says when it was used.
const USED: &str = ".used";

/// Programs in the home folder. Unlike for others, nothing that may hold a
/// setting or a password: they do not get to see the user's home folder.
const PROGRAMS: &[&str] = &[
    ".cargo/bin",
    ".rustup",
    "go/bin",
    "sdk",
    ".nvm",
    ".fnm",
    ".volta",
    ".npm-global",
    ".node",
    ".bun/bin",
    ".deno/bin",
    ".local/share/fnm",
    ".local/share/pnpm",
    ".pyenv",
    ".conda",
    "miniconda3",
    "anaconda3",
    "miniforge3",
    ".local/lib",
    ".local/share/uv/python",
    ".local/share/uv/tools",
    ".local/pipx",
    ".local/share/pipx",
    ".rbenv",
    ".rvm",
    ".gem/ruby",
    ".local/share/gem",
    ".composer/vendor",
    ".config/composer/vendor",
    ".luarocks",
    ".sdkman",
    ".jdks",
    ".jenv",
    ".dotnet",
    ".asdf",
    ".local/share/mise",
    ".local/share/rtx",
    ".local/bin",
    ".ghcup",
    ".opam",
    ".elan",
    ".juliaup",
    ".flutter",
    ".zvm",
    ".nix-profile",
    ".local/state/nix",
    ".linuxbrew",
    "scoop",
    "Library/pnpm",
    "Library/Python",
    "Library/Java",
    "AppData/Roaming/npm",
    "AppData/Roaming/Python",
    "AppData/Roaming/nvm",
    "AppData/Roaming/fnm",
    "AppData/Roaming/uv/python",
    "AppData/Roaming/uv/tools",
    "AppData/Local/fnm",
    "AppData/Local/nvm",
    "AppData/Local/Volta",
    "AppData/Local/Python",
    "AppData/Local/Programs/Python",
    "AppData/Local/Programs/nodejs",
    "AppData/Local/mise",
    "AppData/Local/pnpm",
];

/// Where tools look for themselves in the home folder, which is another one
/// in here: the variable that says so instead.
const AT_HOME: &[(&str, &str)] = &[
    ("RUSTUP_HOME", ".rustup"),
    ("NVM_DIR", ".nvm"),
    ("VOLTA_HOME", ".volta"),
    ("PYENV_ROOT", ".pyenv"),
    ("RBENV_ROOT", ".rbenv"),
    ("ASDF_DATA_DIR", ".asdf"),
    ("MISE_DATA_DIR", ".local/share/mise"),
    ("SDKMAN_DIR", ".sdkman"),
];

/// Caches that a variable moves, for where the home folder stays the user's
/// (Windows).
const CACHES: &[(&str, &str)] = &[
    ("npm_config_cache", "npm"),
    ("PIP_CACHE_DIR", "pip"),
    ("UV_CACHE_DIR", "uv"),
    ("GOCACHE", "go-build"),
    ("GOMODCACHE", "go-mod"),
    ("NUGET_PACKAGES", "nuget"),
    ("CARGO_HOME", "cargo"),
    ("GRADLE_USER_HOME", "gradle"),
];

/// What of a system is no user's.
const SYSTEM: &[&str] = &[
    "/bin",
    "/sbin",
    "/lib",
    "/lib32",
    "/lib64",
    "/libx32",
    "/usr",
    "/etc",
    "/opt",
    "/sys",
    "/nix",
    "/gnu",
    "/snap",
    "/home/linuxbrew/.linuxbrew",
    "/run/current-system",
    // what /etc/resolv.conf leads to
    "/run/systemd/resolve",
    "/run/resolvconf",
    "/run/NetworkManager",
    "/mnt/wsl/resolv.conf",
];

const DEVICES: &[&str] = &[
    "/dev/null",
    "/dev/zero",
    "/dev/full",
    "/dev/random",
    "/dev/urandom",
    "/dev/tty",
];

impl Guest {
    /// The home folder it has, below the fence's own.
    pub fn home(&self) -> Option<PathBuf> {
        Some(self.home_in(&crate::data()?))
    }

    fn home_in(&self, data: &Path) -> PathBuf {
        // (the name of a project has letters that no folder may have)
        let name = crate::there::hash(self.id.as_bytes());
        data.join("shared").join(format!("{name:016x}"))
    }

    /// Makes it, and removes those nobody used for long.
    pub fn make_home(&self) -> Result<PathBuf, String> {
        self.make_home_in(&crate::data().ok_or("not configured")?)
    }

    fn make_home_in(&self, data: &Path) -> Result<PathBuf, String> {
        let dir = self.home_in(data);
        for e in std::fs::read_dir(data.join("shared")).into_iter().flatten() {
            let Ok(path) = e.map(|e| e.path()) else {
                continue;
            };
            let used = std::fs::symlink_metadata(path.join(USED)).and_then(|m| m.modified());
            let age = used.ok().and_then(|t| t.elapsed().ok());
            if path != dir && age.is_some_and(|a| a > OLD) {
                let _ = std::fs::remove_dir_all(&path);
            }
        }
        let made = || {
            std::fs::create_dir_all(&dir)?;
            // (whoever was in it may have put links there)
            for name in ["tmp", USED] {
                let p = dir.join(name);
                if std::fs::symlink_metadata(&p).is_ok_and(|m| m.is_symlink()) {
                    std::fs::remove_file(&p)?;
                }
            }
            std::fs::create_dir_all(dir.join("tmp"))?;
            std::fs::write(dir.join(USED), "")
        };
        made().map_err(|e| format!("{}: {e}", dir.display()))?;
        Ok(crate::rules::real(&dir).unwrap_or(dir))
    }
}

/// Whether this system can keep a terminal of others to a folder, or why not.
pub fn guest_support() -> Result<(), String> {
    crate::support()?;
    #[cfg(target_os = "linux")]
    return crate::linux::guest_support();
    #[cfg(not(target_os = "linux"))]
    Ok(())
}

/// The same for the sites.
pub fn guest_sites_support() -> Result<(), String> {
    guest_support()?;
    crate::proxy::Outer::from_env()
        .map_err(|e| format!("This computer uses {e}, which NotepadEX cannot use."))?;
    crate::sites_support()
}

/// Whether programs on this computer are closed too, as a site is.
pub fn guests_kept_from_here() -> bool {
    !cfg!(windows)
}

/// Whether `folder` holds the home folder: limited to it, others would reach
/// nearly everything.
pub fn holds_home(folder: &Path) -> bool {
    let whole = |p: &Path| real(p).unwrap_or_else(|| p.to_path_buf());
    let folder = whole(folder);
    folder.parent().is_none() || home().is_some_and(|h| whole(&h).starts_with(folder))
}

/// Whether an address in `text` has a password in it.
fn names_password(text: &str) -> bool {
    let rest = text.split_once("://").map(|(_, rest)| rest);
    let user = rest.and_then(|r| r.split(['/', '?', '#']).next()?.rsplit_once('@'));
    user.is_some_and(|(user, _)| user.contains(':'))
}

pub(crate) fn command(
    limits: &Limits,
    guest: &Guest,
    program: &Path,
    setup: &Setup,
) -> Result<Command, String> {
    let cannot = |e: String| format!("The terminal cannot be limited for the others. {e}");
    guest_support().map_err(cannot)?;
    if limits.projects.iter().any(|p| holds_home(p)) {
        return Err(cannot(
            "The shared folder holds your home folder, so nearly everything would be open.".into(),
        ));
    }
    if limits.sites.is_some() {
        guest_sites_support().map_err(cannot)?;
    }
    let own = guest.make_home_in(&setup.data).map_err(cannot)?;
    let rules = rules(limits, guest, &own, setup);
    let door = limits.sites.as_ref().map(Limits::door).transpose()?;
    let held = crate::Held::Guest;
    let mut cmd = crate::fence(program, &rules, door.as_ref(), &setup.data, held)?;
    for (name, value) in std::env::vars_os() {
        let proxy = |n: &str| n.to_ascii_uppercase().ends_with("_PROXY");
        let secret = match (name.to_str(), value.to_str()) {
            (Some(n), Some(v)) => crate::is_secret(n) || (names_password(v) && !proxy(n)),
            _ => true,
        };
        if secret {
            cmd.env_remove(name);
        }
    }
    // Its own programs are reached without the proxy, but not those of the
    // user: when they are allowed, the way there is the proxy.
    let here = |s: &Sites| s.list.iter().any(|s| crate::sites::names_here(s));
    let all = limits.sites.as_ref().is_some_and(here);
    for (name, value) in (door.iter()).flat_map(|d| crate::proxy::variables(d, all)) {
        match value {
            Some(v) => cmd.env(name, v),
            None => cmd.env_remove(name),
        };
    }
    environment(&mut cmd, &own);
    Ok(cmd)
}

/// The variables that lead to folders.
fn environment(cmd: &mut Command, own: &Path) {
    let user = home();
    if let Some(h) = &user {
        for (name, p) in AT_HOME {
            let p = h.join(p);
            if std::env::var_os(name).is_none() && p.is_dir() {
                cmd.env(name, p);
            }
        }
    }
    cmd.env("HOME", own);
    if cfg!(windows) {
        // (what starts it looks the user's folders up by the others)
        for (name, p) in CACHES {
            cmd.env(name, own.join("caches").join(p));
        }
        return;
    }
    for (name, _) in CACHES {
        cmd.env_remove(name);
    }
    for name in [
        "XDG_CACHE_HOME",
        "XDG_CONFIG_HOME",
        "XDG_DATA_HOME",
        "XDG_STATE_HOME",
        "XDG_RUNTIME_DIR",
        "WAYLAND_DISPLAY",
        "DISPLAY",
        "TMUX",
        "GOPATH",
        "GIT_CONFIG_GLOBAL",
    ] {
        cmd.env_remove(name);
    }
    for name in ["TMPDIR", "TEMP", "TMP"] {
        cmd.env(name, own.join("tmp"));
    }
}

fn rules(limits: &Limits, guest: &Guest, own: &Path, setup: &Setup) -> Rules {
    let mut r = Rules::default();
    let home = home();
    let home = home.as_deref();
    if cfg!(target_os = "macos") {
        // (its programs stop when they cannot read `/`)
        r.open(Path::new("/"), Read);
        for p in [
            "/Users",
            "/Volumes",
            "/tmp",
            "/var/tmp",
            "/private/var/folders",
            "/dev",
        ] {
            r.close(Path::new(p));
        }
        r.open(Path::new("/dev/fd"), Write);
        r.open(Path::new("/dev/dtracehelper"), Write);
    } else if !cfg!(windows) {
        r.close(Path::new("/"));
        for p in SYSTEM {
            r.open(Path::new(p), Read);
        }
        r.open(Path::new("/proc"), Write);
    }
    if !cfg!(windows) {
        for p in DEVICES {
            r.open(Path::new(p), Write);
        }
        if let Some(tty) = &guest.tty {
            r.open(tty, Write);
        }
    }
    if let Some(h) = home {
        if !cfg!(windows) {
            r.close(h);
        }
        for s in SECRETS {
            r.close(&h.join(s));
        }
        for p in PROGRAMS {
            r.open(&h.join(p), Read);
        }
    }
    // tools in unusual places
    let wide = |p: &Path| p.parent().is_none() || home.is_some_and(|h| h.starts_with(p));
    let open_tool = |r: &mut Rules, p: &Path| {
        if p.is_absolute() && !wide(p) && !of_windows(p) {
            r.open(p, Read);
        }
    };
    let on_path = |r: &mut Rules, path: &std::ffi::OsStr| {
        for dir in std::env::split_paths(path) {
            let all = installed_in(&dir, home);
            // (a repository of the user's with a `bin` is not installed)
            open_tool(
                r,
                if all.join(".git").exists() {
                    &dir
                } else {
                    &all
                },
            );
        }
    };
    for (name, access) in TOOL_VARIABLES {
        let value = std::env::var_os(name).filter(|v| !v.is_empty());
        // (what is written is a cache, and in Gradle's folder are passwords)
        if let Some(v) = value.filter(|_| *access == Read && *name != "GRADLE_USER_HOME") {
            open_tool(&mut r, Path::new(&v));
        }
    }
    on_path(&mut r, &std::env::var_os("PATH").unwrap_or_default());
    r.for_one = true;
    for (name, value) in &limits.tools {
        if name == "PATH" {
            on_path(&mut r, value.as_ref());
        } else {
            open_tool(&mut r, Path::new(value));
        }
    }
    r.for_one = false;
    for p in &setup.read {
        r.insist(p, Read);
    }
    r.for_one = true;
    r.insist(own, Write);
    for p in &limits.projects {
        r.insist(p, Write);
    }
    // (its node_modules/.bin may be on the PATH)
    r.merge_tools();
    for f in &limits.folders {
        r.insist(&f.path, if f.write { Write } else { Read });
    }
    r
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn passwords_in_addresses() {
        assert!(names_password("postgres://me:pw@db.example.com/x"));
        assert!(names_password("https://:pw@example.com"));
        for text in [
            "https://example.com/a:b@c",
            "https://me@example.com",
            "a:b@c",
            "/usr/bin",
        ] {
            assert!(!names_password(text), "{text}");
        }
    }

    #[test]
    fn the_home_folder_is_too_much() {
        let Some(home) = home() else { return };
        assert!(holds_home(&home));
        assert!(holds_home(home.parent().unwrap()));
        assert!(!holds_home(&home.join("project")));
    }

    #[test]
    fn homes_are_removed_in_time() {
        let data = std::env::temp_dir().join(format!("nex-fence-guest-{}", std::process::id()));
        let of = |id: &str| Guest {
            id: id.into(),
            tty: None,
        };
        let old = of("a").make_home_in(&data).unwrap();
        let new = of("b").make_home_in(&data).unwrap();
        assert!(old.is_dir() && new.is_dir() && old != new);
        let used = std::fs::File::options()
            .write(true)
            .open(old.join(USED))
            .unwrap();
        used.set_modified(std::time::SystemTime::now() - 2 * OLD)
            .unwrap();
        drop(used);
        of("b").make_home_in(&data).unwrap();
        assert!(!old.exists() && new.is_dir());
        std::fs::remove_dir_all(&data).unwrap();
    }
}
