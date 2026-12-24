//! Beyond Notepad++: where the tools of a file run, when that is not this
//! computer. A file of a remote folder belongs to its SSH server, one of a
//! dev container to the container (crate::ssh), and one of a WSL distro
//! (crate::wsl) to the distro, which is a [`Server`] here too: programs run
//! in it with the same functions, given the paths it knows.
//!
//! crate::ssh::locate does not answer for WSL, whose files Windows opens
//! itself; [`locate`] does.

use crate::ssh::{quote, Kind, Server};
use std::path::{Path, PathBuf};

/// The server that runs the tools of `path`, and the path there.
pub fn locate(path: &Path) -> Option<(Server, String)> {
    if let Some((distro, linux)) = crate::wsl::locate(path) {
        return Some((Server::wsl(&distro), linux));
    }
    crate::ssh::locate(path)
}

/// How a program on `server` names the file `path` of the editor; `None`
/// for a file that is not there.
pub fn path_on(server: &Server, path: &Path) -> Option<String> {
    if let Some(distro) = server.distro() {
        return crate::wsl::linux_path(&distro, path);
    }
    let (of, there) = crate::ssh::locate(path)?;
    (of == *server).then_some(there)
}

/// `text` with the paths of the editor in it as `server` names them: the
/// whole of it when it is a path, else the folder in front of each.
pub fn text_on(server: &Server, text: &str) -> String {
    let absolute = Path::new(text).is_absolute();
    if let Some(path) = absolute.then(|| path_on(server, Path::new(text))).flatten() {
        return path;
    }
    let root = crate::ssh::local_of(server, "/")
        .to_string_lossy()
        .into_owned();
    let root = root.trim_end_matches(['/', '\\']);
    if !text.contains(root) {
        return text.to_string();
    }
    let out = text.replace(root, "");
    if cfg!(windows) {
        out.replace('\\', "/")
    } else {
        out
    }
}

/// What a user calls `server`, after "on" or "in".
pub fn label(server: &Server) -> String {
    match server.kind {
        Kind::Ssh => server.to_string(),
        Kind::Wsl => format!("{} (WSL)", server.host),
        Kind::Docker | Kind::Podman => match crate::container::cached(server) {
            Some(i) if !i.name.is_empty() => format!("{} (dev container)", i.name),
            _ => format!("{} (container)", server.host),
        },
    }
}

/// `script` for `/bin/sh`, whatever the user's shell is.
pub fn sh(script: &str) -> String {
    format!("exec /bin/sh -c {}", quote(script))
}

/// Runs `script` on `server` with /bin/sh and the PATH of a terminal
/// there: its output.
#[cfg(not(target_arch = "wasm32"))]
pub fn run(server: &Server, script: &str) -> Result<String, String> {
    crate::ssh::run(server, &crate::ssh::login_shell(server, &sh(script)))
        .map_err(|e| format!("{}: {e}", label(server)))
}

/// A platform as nex-lsp names it (`linux-x64`), of the output of
/// `uname -sm`.
pub fn parse_platform(uname: &str) -> Option<&'static str> {
    let mut words = uname.split_whitespace();
    let (os, arch) = (words.next()?, words.next()?);
    let arm = matches!(arch, "aarch64" | "arm64");
    let x64 = matches!(arch, "x86_64" | "amd64");
    match os {
        "Linux" if x64 => Some("linux-x64"),
        "Linux" if arm => Some("linux-arm64"),
        "Darwin" if x64 => Some("macos-x64"),
        "Darwin" if arm => Some("macos-arm64"),
        _ => None,
    }
}

/// The variables `env -0` lists, or `env` where it has no `-0`.
pub fn parse_env(text: &str) -> Vec<(String, String)> {
    let end = if text.contains('\0') { '\0' } else { '\n' };
    text.split(end)
        .filter_map(|l| l.split_once('='))
        .filter(|(k, _)| {
            !k.is_empty()
                && !k.starts_with(|c: char| c.is_ascii_digit())
                && k.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
        })
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect()
}

/// The condition of a shell script that is true when something listens on
/// `port`.
pub fn listening(port: u16) -> String {
    format!(
        "if [ -r /proc/net/tcp ]; then cat /proc/net/tcp /proc/net/tcp6 2>/dev/null | \
         grep -qi ':{port:04X} [0-9A-F]*:0000 0A'; else netstat -an 2>/dev/null | \
         grep -q '[.:]{port} .*LISTEN'; fi"
    )
}

/// What connects its input and output to a port there, with whatever the
/// server has for it.
pub fn relay_script(host: &str, port: u16) -> String {
    let bash = format!(
        "exec 3<>/dev/tcp/{host}/{port} || exit 1; exec 4<&0; cat <&4 >&3 & p=$!; cat <&3; kill $p 2>/dev/null"
    );
    let python = format!(
        "import socket,sys,threading,os\ns=socket.create_connection((\"{host}\",{port}))\ndef up():\n while True:\n  d=os.read(0,65536)\n  if not d: break\n  s.sendall(d)\n s.shutdown(1)\nthreading.Thread(target=up,daemon=True).start()\nwhile True:\n d=s.recv(65536)\n if not d: break\n os.write(1,d)\nos._exit(0)"
    );
    format!(
        "if command -v socat >/dev/null 2>&1; then exec socat - TCP:{host}:{port}; \
         elif command -v bash >/dev/null 2>&1; then exec bash -c {}; \
         elif command -v nc >/dev/null 2>&1; then exec nc {host} {port}; \
         elif command -v python3 >/dev/null 2>&1; then exec python3 -c {}; fi; exit 127",
        quote(&bash),
        quote(&python)
    )
}

#[cfg(not(target_arch = "wasm32"))]
pub use native::*;

#[cfg(not(target_arch = "wasm32"))]
mod native {
    use super::*;
    use std::collections::HashMap;
    use std::sync::{Mutex, OnceLock};

    /// The platform of `server`, asked once.
    pub fn platform(server: &Server) -> Result<&'static str, String> {
        static KNOWN: OnceLock<Mutex<HashMap<Server, &'static str>>> = OnceLock::new();
        let known = KNOWN.get_or_init(Default::default);
        if let Some(p) = known.lock().unwrap_or_else(|e| e.into_inner()).get(server) {
            return Ok(p);
        }
        let out = run(server, "uname -sm")?;
        // a login shell may greet before it
        let p = out.lines().rev().find_map(parse_platform).ok_or_else(|| {
            format!(
                "{}: debug adapters do not run on this system ({})",
                label(server),
                out.trim()
            )
        })?;
        known
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(server.clone(), p);
        Ok(p)
    }

    /// The environment of a terminal on `server`.
    pub fn environment(server: &Server) -> Result<Vec<(String, String)>, String> {
        const MARK: &str = "__NEX_ENV__";
        let out = run(server, &format!("echo {MARK}; env -0 2>/dev/null || env"))?;
        let text = out
            .split_once(&format!("{MARK}\n"))
            .map_or("", |(_, rest)| rest);
        Ok(parse_env(text))
    }

    /// A port nothing listens on there.
    pub fn free_port(server: &Server) -> Result<u16, String> {
        use std::hash::{BuildHasher, Hasher};
        let seed = std::collections::hash_map::RandomState::new()
            .build_hasher()
            .finish();
        // below the ports systems give out themselves
        let ports: Vec<u16> = (0..8)
            .map(|i| 20_000 + ((seed >> (i * 7)) % 12_000) as u16)
            .collect();
        let mut script = String::new();
        for p in &ports {
            script.push_str(&format!(
                "if {}; then :; else echo port={p}; exit 0; fi; ",
                listening(*p)
            ));
        }
        script.push_str("exit 1");
        run(server, &script)?
            .lines()
            .find_map(|l| l.trim().strip_prefix("port=")?.parse().ok())
            .ok_or_else(|| format!("{}: no free port was found", label(server)))
    }
}

/// The path the editor has for `path`, a program's word for a file on
/// `server`; a name that is no whole path stays as it is.
pub fn local_of(server: &Server, path: &str) -> PathBuf {
    if path.starts_with('/') {
        crate::ssh::local_of(server, path)
    } else {
        PathBuf::from(path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wsl::Distro;

    #[test]
    fn paths_and_texts_of_a_server() {
        let server = Server::parse("me@host").unwrap();
        let at = |p: &str| crate::ssh::local_of(&server, p);
        assert_eq!(
            path_on(&server, &at("/srv/a:b/x.py")).as_deref(),
            Some("/srv/a:b/x.py")
        );
        let other = Server::parse("me@other").unwrap();
        assert_eq!(path_on(&other, &at("/srv/x.py")), None);
        assert_eq!(path_on(&server, Path::new("/srv/x.py")), None);
        assert_eq!(
            text_on(&server, &at("/srv/a:b").to_string_lossy()),
            "/srv/a:b"
        );
        let text = format!("--file={}", at("/srv/x.py").display());
        assert_eq!(text_on(&server, &text), "--file=/srv/x.py");
        assert_eq!(text_on(&server, "a\\b --x"), "a\\b --x");
        assert_eq!(local_of(&server, "/srv/x.py"), at("/srv/x.py"));
        assert_eq!(local_of(&server, "<string>"), PathBuf::from("<string>"));
    }

    #[test]
    fn paths_of_a_distro() {
        let server = Server::wsl(&Distro {
            host: "wsl$".into(),
            name: "Ubuntu 24".into(),
        });
        let path = Path::new(r"\\wsl$\Ubuntu 24\home\me\a.py");
        assert_eq!(path_on(&server, path).as_deref(), Some("/home/me/a.py"));
        assert_eq!(
            path_on(&server, Path::new(r"C:\src\a.py")).as_deref(),
            Some("/mnt/c/src/a.py")
        );
        assert_eq!(local_of(&server, "/home/me/a.py"), path);
        assert_eq!(local_of(&server, "/mnt/c/src"), PathBuf::from(r"C:\src"));
        assert_eq!(label(&server), "Ubuntu 24 (WSL)");
        assert!(!server.is_container());
    }

    #[test]
    fn environments() {
        let pairs = |t: &str| -> Vec<String> {
            let list = parse_env(t).into_iter();
            list.map(|(k, v)| format!("{k}:{v}")).collect()
        };
        assert_eq!(
            pairs("A=1\0BASH_FUNC_x%%=() { :\n}\0B=x\ny=z\0"),
            ["A:1", "B:x\ny=z"]
        );
        assert_eq!(pairs("A=1\nB=a=b\n"), ["A:1", "B:a=b"]);
    }

    #[test]
    fn platforms() {
        assert_eq!(parse_platform("Linux x86_64\n"), Some("linux-x64"));
        assert_eq!(parse_platform("Linux aarch64"), Some("linux-arm64"));
        assert_eq!(parse_platform("Darwin arm64"), Some("macos-arm64"));
        assert_eq!(parse_platform("FreeBSD amd64"), None);
        assert_eq!(parse_platform("Welcome"), None);
    }
}
