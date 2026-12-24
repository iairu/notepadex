//! The computer a dev container is made on: this one, or the SSH server
//! that the folder is on. On a server everything the container is made
//! from is there: the folder, the files of devcontainer.json, `docker` and
//! `initializeCommand`. Paths of a server have `/` on every system
//! NotepadEX runs on, so they are put together by [`Host::join`].

use super::config;
use nex_core::container;
use nex_core::ssh::{self, in_dir, login_shell, quote, Kind, Server};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

pub struct Host {
    /// None: this computer.
    pub via: Option<Server>,
    linux: bool,
    ids: Option<(u32, u32)>,
    /// The environment of the server's login shell.
    env: HashMap<String, String>,
}

const START: &str = "__NEX_HOST_START__";
const END: &str = "__NEX_HOST_END__";

impl Host {
    /// This computer, or the server `via`, which is asked about itself.
    pub fn reach(via: Option<&Server>) -> Result<Host, String> {
        let Some(via) = via else {
            return Ok(Host {
                via: None,
                linux: cfg!(target_os = "linux"),
                ids: own_ids(),
                env: HashMap::new(),
            });
        };
        // Docker may have been installed since it was looked for
        ssh::forget(via);
        let script = format!(
            "echo; echo {START}; uname -s; id -u; id -g; if [ -r /proc/self/environ ]; then cat /proc/self/environ; else env | tr '\\n' '\\0'; fi; echo; echo {END}"
        );
        let out = ask(via, &login_shell(via, &script))?;
        let mut host = parse_host(&out)
            .ok_or_else(|| format!("{via} has no POSIX shell, which dev containers need there"))?;
        host.via = Some(via.clone());
        Ok(host)
    }

    /// As messages name it.
    pub fn name(&self) -> String {
        name(self.via.as_ref())
    }

    pub fn windows(&self) -> bool {
        self.via.is_none() && cfg!(windows)
    }

    pub fn linux(&self) -> bool {
        self.linux
    }

    /// The numbers of the user and the group.
    pub fn ids(&self) -> Option<(u32, u32)> {
        self.ids
    }

    pub fn env(&self, name: &str) -> Option<String> {
        match self.via {
            Some(_) => self.env.get(name).cloned(),
            None => std::env::var(name).ok(),
        }
    }

    // ----- files -----

    pub fn join(&self, dir: &Path, rel: &str) -> PathBuf {
        join(self.via.as_ref(), dir, rel)
    }

    pub fn canonicalize(&self, path: &Path) -> Result<PathBuf, String> {
        let Some(via) = &self.via else {
            return std::fs::canonicalize(path).map_err(|e| format!("{}: {e}", path.display()));
        };
        let p = quote(&path.to_string_lossy());
        // `readlink -f` is not on every macOS
        let script = format!(
            "p={p}; if [ -d \"$p\" ]; then cd \"$p\" && pwd -P; elif [ -e \"$p\" ]; then \
             readlink -f \"$p\" 2>/dev/null || (cd \"$(dirname \"$p\")\" && printf '%s/%s\\n' \"$(pwd -P)\" \"$(basename \"$p\")\"); \
             else echo \"$p: No such file or directory\" >&2; exit 1; fi"
        );
        let out = ask(via, &script)?;
        Ok(PathBuf::from(out.trim_end_matches('\n')))
    }

    pub fn read(&self, path: &Path) -> Result<Vec<u8>, String> {
        match &self.via {
            Some(via) => ssh::run_bytes(
                via,
                &format!("cat {}", quote(&path.to_string_lossy())),
                None,
            ),
            None => std::fs::read(path).map_err(|e| format!("{}: {e}", path.display())),
        }
    }

    /// The repository `folder` is in, else the folder.
    pub fn git_root(&self, folder: &Path) -> PathBuf {
        match &self.via {
            Some(via) => {
                ssh::find_root(via, &folder.to_string_lossy(), &[".git".into()]).map(PathBuf::from)
            }
            None => folder
                .ancestors()
                .find(|d| d.join(".git").exists())
                .map(Path::to_path_buf),
        }
        .unwrap_or_else(|| folder.to_path_buf())
    }

    /// Folder `dir` of the host, on this computer: a copy of one of a
    /// server, kept in `cache`.
    pub fn folder_here(&self, dir: &Path, cache: &Path) -> Result<PathBuf, String> {
        let Some(via) = &self.via else {
            return Ok(dir.to_path_buf());
        };
        let script = in_dir(&dir.to_string_lossy(), "tar -chf - .");
        super::features::keep(&ssh::run_bytes(via, &script, None)?, cache)
    }

    /// Folder `dir` of this computer where `docker` of the host sees it:
    /// on a server a copy, in the cache folder there. With what removes it.
    pub fn send_folder(&self, dir: &Path, name: &str) -> Result<PathBuf, String> {
        let Some(via) = &self.via else {
            return Ok(dir.to_path_buf());
        };
        let mut tar = tar::Builder::new(Vec::new());
        let data = tar
            .append_dir_all(".", dir)
            .and_then(|_| tar.into_inner())
            .map_err(|e| format!("{}: {e}", dir.display()))?;
        let to = self.cache().join("builds");
        let to = self.join(&to, name);
        let script = format!(
            "rm -rf {0} && mkdir -p {0} && tar -xf - -C {0}",
            quote(&to.to_string_lossy())
        );
        ssh::run_bytes(via, &script, Some(&data))?;
        Ok(to)
    }

    /// Removes the copy [`Host::send_folder`] made.
    pub fn drop_folder(&self, sent: &Path) {
        if let Some(via) = &self.via {
            let _ = ssh::run(via, &format!("rm -rf {}", quote(&sent.to_string_lossy())));
        }
    }

    /// Writes `text` as a file of the cache folder.
    pub fn write_cached(&self, dir: &str, name: &str, text: &str) -> Result<PathBuf, String> {
        let dir = self.join(&self.cache(), dir);
        let file = self.join(&dir, name);
        match &self.via {
            Some(via) => {
                let script = format!(
                    "mkdir -p {} && cat > {}",
                    quote(&dir.to_string_lossy()),
                    quote(&file.to_string_lossy())
                );
                ssh::run_bytes(via, &script, Some(text.as_bytes()))?;
            }
            None => std::fs::create_dir_all(&dir)
                .and_then(|_| std::fs::write(&file, text))
                .map_err(|e| format!("{}: {e}", file.display()))?,
        }
        Ok(file)
    }

    /// Where the host keeps what containers are made from.
    fn cache(&self) -> PathBuf {
        if self.via.is_none() {
            return cache_dir();
        }
        let base = self
            .env("XDG_CACHE_HOME")
            .filter(|d| d.starts_with('/'))
            .unwrap_or_else(|| format!("{}/.cache", self.env("HOME").unwrap_or_default()));
        PathBuf::from(format!("{base}/notepadex/devcontainers"))
    }

    // ----- programs -----

    pub fn run_engine(&self, kind: Kind, args: &[&str]) -> Result<String, String> {
        container::run_engine(self.via.as_ref(), kind, args)
    }

    /// `docker args`, its progress in lines.
    pub fn engine<S: AsRef<str>>(&self, kind: Kind, args: &[S]) -> Command {
        match &self.via {
            Some(via) => {
                let line = container::words(via, kind, args).join(" ");
                ssh::command(via, &format!("env BUILDKIT_PROGRESS=plain {line}"))
            }
            None => {
                let mut c = container::command(None, kind, args);
                c.env("BUILDKIT_PROGRESS", "plain");
                c
            }
        }
    }

    /// Program `argv` in folder `dir`.
    pub fn program(&self, argv: &[String], dir: &Path) -> Command {
        if let Some(via) = &self.via {
            let line: Vec<String> = argv.iter().map(|a| quote(a)).collect();
            let script = login_shell(via, &line.join(" "));
            return ssh::command(via, &in_dir(&dir.to_string_lossy(), &script));
        }
        let mut c = quiet(&argv[0]);
        c.args(&argv[1..]).current_dir(config::plain_path(dir));
        c
    }

    /// `git config --global key`: the server's, else this computer's.
    pub fn git_config(&self, key: &str) -> Option<String> {
        let there = self.via.as_ref().and_then(|via| {
            let script = format!("git config --global {}", quote(key));
            ssh::run(via, &login_shell(via, &script)).ok()
        });
        there
            .or_else(|| {
                let mut c = quiet("git");
                c.args(["config", "--global", key]).stdin(Stdio::null());
                let out = c.output().ok().filter(|o| o.status.success())?;
                Some(String::from_utf8_lossy(&out.stdout).into_owned())
            })
            .map(|v| v.trim().to_string())
            .filter(|v| !v.is_empty())
    }
}

/// "this computer", or the server.
pub fn name(via: Option<&Server>) -> String {
    via.map_or_else(|| "this computer".into(), Server::to_string)
}

pub fn join(via: Option<&Server>, dir: &Path, rel: &str) -> PathBuf {
    if via.is_none() {
        return dir.join(rel);
    }
    if rel.starts_with('/') {
        return PathBuf::from(rel);
    }
    let dir = dir.to_string_lossy();
    PathBuf::from(format!("{}/{rel}", dir.trim_end_matches('/')))
}

/// Where this computer keeps images' build files and features.
pub fn cache_dir() -> PathBuf {
    let root = ssh::cache_root();
    root.parent().unwrap_or(&root).join("devcontainers")
}

/// Runs `script` on `via`; a refused login says what to do about it.
fn ask(via: &Server, script: &str) -> Result<String, String> {
    ssh::run(via, script).map_err(|e| crate::sftp::login_hint(e))
}

/// A configuration found in a folder of a server, and its text.
type Found = (PathBuf, String);

/// Folder `path` of server `via` with its links kept, and its
/// configurations, as [`config::find`] finds them here.
pub fn look(via: &Server, path: &str) -> Result<(String, Vec<Found>), String> {
    let script = format!(
        "cd {} && printf '%s\\0' \"$PWD\" && for f in .devcontainer/devcontainer.json .devcontainer.json .devcontainer/*/devcontainer.json; do \
         if [ -f \"$f\" ]; then printf '%s\\0' \"$f\"; cat \"$f\"; printf '\\0'; fi; done",
        if path.is_empty() { "\"$HOME\"".into() } else { quote(path) }
    );
    let out = ask(via, &script)?;
    let mut parts = out.split('\0');
    let folder = parts.next().unwrap_or("").to_string();
    if !folder.starts_with('/') {
        return Err(format!("{via} did not answer as a POSIX shell does"));
    }
    let mut found = Vec::new();
    while let (Some(file), Some(text)) = (parts.next(), parts.next()) {
        let file = join(Some(via), Path::new(&folder), file);
        found.push((file, text.to_string()));
    }
    Ok((folder, found))
}

/// Makes file `path` of server `via`; one that is there already stays.
pub fn create(via: &Server, path: &Path, text: &str) -> Result<(), String> {
    let p = quote(&path.to_string_lossy());
    let script = format!("mkdir -p \"$(dirname {p})\" && set -C && cat > {p}");
    ssh::run_input(via, &script, Some(text.as_bytes())).map(|_| ())
}

fn parse_host(out: &str) -> Option<Host> {
    let from = out.find(START)? + START.len();
    let to = from + out[from..].rfind(END)?;
    let mut parts = out[from..to]
        .trim_start_matches(['\r', '\n'])
        .splitn(4, '\n');
    let system = parts.next()?.trim();
    let mut id = || parts.next()?.trim().parse::<u32>().ok();
    let ids = (id(), id());
    let env = parts
        .next()?
        .split('\0')
        .filter_map(|p| p.split_once('='))
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect();
    Some(Host {
        via: None,
        linux: system == "Linux",
        ids: ids.0.zip(ids.1),
        env,
    })
}

/// A program of this computer, with no console window.
fn quiet(program: &str) -> Command {
    #[cfg_attr(not(windows), allow(unused_mut))]
    let mut c = Command::new(program);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        c.creation_flags(CREATE_NO_WINDOW);
    }
    c
}

#[cfg(unix)]
fn own_ids() -> Option<(u32, u32)> {
    let id = |flag: &str| {
        let out = Command::new("id").arg(flag).output().ok()?;
        String::from_utf8_lossy(&out.stdout).trim().parse().ok()
    };
    Some((id("-u")?, id("-g")?))
}

#[cfg(not(unix))]
fn own_ids() -> Option<(u32, u32)> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_a_server_says_of_itself() {
        let out =
            format!("Welcome!\n\n{START}\nLinux\n1000\n1001\nHOME=/home/me\0A=x\ny\0\n{END}\n");
        let h = parse_host(&out).unwrap();
        assert!(h.linux);
        assert_eq!(h.ids, Some((1000, 1001)));
        assert_eq!(h.env["HOME"], "/home/me");
        assert_eq!(h.env["A"], "x\ny");
        assert!(parse_host("'uname' is not recognized").is_none());
    }

    #[test]
    fn paths_of_a_server() {
        let via = Server::parse("me@box").unwrap();
        let of = |dir: &str, rel: &str| {
            let p = join(Some(&via), Path::new(dir), rel);
            p.to_string_lossy().into_owned()
        };
        assert_eq!(of("/srv/app", "../Dockerfile"), "/srv/app/../Dockerfile");
        assert_eq!(of("/", ".devcontainer.json"), "/.devcontainer.json");
        assert_eq!(of("/srv", "/etc/x"), "/etc/x");
    }
}
