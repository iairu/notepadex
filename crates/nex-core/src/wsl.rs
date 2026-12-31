//! Beyond Notepad++: the Windows Subsystem for Linux, as VS Code and Zed
//! support it. The files of a WSL distro are reached from Windows as
//! `\\wsl.localhost\<distro>\...` (or the older `\\wsl$\<distro>\...`);
//! inside the distro the same file is `/...`, and Windows drives are
//! `/mnt/c/...`. This module translates between the two and runs programs
//! (git, language servers, shells) inside the distro with `wsl.exe`, so
//! that they see Linux paths, Linux line endings and Linux permissions.
//!
//! The path functions are pure and work on every platform (so they are
//! tested everywhere); [`locate`] only finds WSL paths on Windows.

use std::path::{Path, PathBuf};

/// A distro, and how Windows names its share.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Distro {
    /// `wsl.localhost` or `wsl$`, as the path had it.
    pub host: String,
    /// `Ubuntu`, `Debian`...
    pub name: String,
}

impl Distro {
    pub fn new(name: &str) -> Distro {
        Distro {
            host: "wsl.localhost".into(),
            name: name.into(),
        }
    }

    /// The Windows path of `linux` (an absolute Linux path) in this distro:
    /// `/mnt/c/x` is `C:\x`, anything else `\\wsl.localhost\<distro>\...`.
    pub fn windows_path(&self, linux: &str) -> PathBuf {
        if let Some(drive) = mnt_drive(linux) {
            return drive;
        }
        let rest = linux.trim_start_matches('/').replace('/', "\\");
        let mut s = format!(r"\\{}\{}\", self.host, self.name);
        s.push_str(&rest);
        if rest.is_empty() {
            s.pop();
        }
        PathBuf::from(s)
    }

    /// The `file://` URI prefix of this distro's share, as
    /// `nex_lsp::uri::path_to_uri` writes the paths in it: everything
    /// before the Linux path's first `/`.
    pub fn uri_prefix(&self) -> String {
        format!(
            "file://{}/{}",
            self.host.replace('$', "%24"),
            uri_escape(&self.name)
        )
    }
}

fn uri_escape(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

fn is_sep(c: char) -> bool {
    c == '\\' || c == '/'
}

/// `\\wsl.localhost\Ubuntu\home\me\a.txt` -> (Ubuntu, `/home/me/a.txt`).
/// Also `\\wsl$\...`, `//wsl.localhost/...` and the verbatim
/// `\\?\UNC\wsl.localhost\...` that `std::fs::canonicalize` gives. `None`
/// for any other path. Works the same on every platform.
pub fn split(path: &Path) -> Option<(Distro, String)> {
    split_str(&path.to_string_lossy())
}

pub fn split_str(s: &str) -> Option<(Distro, String)> {
    let mut chars = s.chars();
    if !(chars.next().is_some_and(is_sep) && chars.next().is_some_and(is_sep)) {
        return None;
    }
    let mut rest = &s[2..];
    // \\?\UNC\host\...
    if rest.len() >= 6
        && rest.starts_with('?')
        && rest[1..].starts_with(is_sep)
        && rest[2..5].eq_ignore_ascii_case("UNC")
        && rest[5..].starts_with(is_sep)
    {
        rest = &rest[6..];
    }
    let host_end = rest.find(is_sep)?;
    let host = &rest[..host_end];
    if !(host.eq_ignore_ascii_case("wsl.localhost") || host.eq_ignore_ascii_case("wsl$")) {
        return None;
    }
    let rest = &rest[host_end + 1..];
    let name_end = rest.find(is_sep).unwrap_or(rest.len());
    let name = &rest[..name_end];
    if name.is_empty() {
        return None;
    }
    let mut linux = rest[name_end..].replace('\\', "/");
    if linux.is_empty() {
        linux.push('/');
    }
    Some((
        Distro {
            host: host.to_string(),
            name: name.to_string(),
        },
        linux,
    ))
}

/// `/mnt/c/src/x` -> `C:\src\x`.
fn mnt_drive(linux: &str) -> Option<PathBuf> {
    let rest = linux.strip_prefix("/mnt/")?;
    let mut it = rest.chars();
    let letter = it.next().filter(char::is_ascii_alphabetic)?;
    let after = &rest[1..];
    if !(after.is_empty() || after.starts_with('/')) {
        return None;
    }
    let tail = after.trim_start_matches('/').replace('/', "\\");
    Some(PathBuf::from(format!(
        "{}:\\{}",
        letter.to_ascii_uppercase(),
        tail
    )))
}

/// How a program in `distro` names the Windows path `path`: a path of the
/// distro's share is its Linux path, `C:\x` is `/mnt/c/x`. `None` for a
/// path of another distro or a network share.
pub fn linux_path(distro: &Distro, path: &Path) -> Option<String> {
    let s = path.to_string_lossy();
    if let Some((d, linux)) = split_str(&s) {
        return d.name.eq_ignore_ascii_case(&distro.name).then_some(linux);
    }
    let s = s.strip_prefix(r"\\?\").unwrap_or(&s);
    let b = s.as_bytes();
    if b.len() >= 2 && b[0].is_ascii_alphabetic() && b[1] == b':' {
        let tail = s[2..].replace('\\', "/");
        let tail = tail.trim_start_matches('/');
        let mut out = format!("/mnt/{}", (b[0] as char).to_ascii_lowercase());
        if !tail.is_empty() {
            out.push('/');
            out.push_str(tail);
        }
        return Some(out);
    }
    None
}

/// The plain form of a WSL path: `\\?\UNC\wsl.localhost\D\x` and
/// `//wsl.localhost/D/x` become `\\wsl.localhost\D\x`. Other paths are
/// returned as they are.
pub fn normalize(path: &Path) -> PathBuf {
    match split(path) {
        Some((d, linux)) => {
            let rest = linux.trim_start_matches('/').replace('/', "\\");
            let mut s = format!(r"\\{}\{}", d.host, d.name);
            if !rest.is_empty() {
                s.push('\\');
                s.push_str(&rest);
            }
            PathBuf::from(s)
        }
        None => path.to_path_buf(),
    }
}

/// The distro of `path` and its Linux path there, on Windows. Elsewhere
/// there is no WSL: always `None`.
pub fn locate(path: &Path) -> Option<(Distro, String)> {
    if cfg!(windows) {
        split(path)
    } else {
        None
    }
}

/// Whether `path` is in a WSL distro (on Windows).
pub fn is_wsl(path: &Path) -> bool {
    locate(path).is_some()
}

/// The output of `wsl.exe --list`: UTF-16LE, one name a line, the
/// default one marked "(Default)" with `--verbose`. Only the names.
pub fn parse_list(bytes: &[u8]) -> Vec<String> {
    let utf16 = bytes.len() >= 2
        && bytes.len().is_multiple_of(2)
        && (bytes[1] == 0 || bytes.starts_with(&[0xFF, 0xFE]));
    let text = if utf16 {
        let units: Vec<u16> = bytes
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| u16::from_le_bytes(*c))
            .collect();
        String::from_utf16_lossy(&units)
    } else {
        String::from_utf8_lossy(bytes).into_owned()
    };
    text.trim_start_matches('\u{feff}')
        .lines()
        .map(|l| l.trim().trim_matches('\0').trim())
        .filter(|l| !l.is_empty())
        .map(str::to_string)
        .collect()
}

/// The text between the markers [`login_path`] prints around `$PATH`.
pub fn parse_marked(out: &str, start: &str, end: &str) -> Option<String> {
    let a = out.find(start)? + start.len();
    let b = out[a..].find(end)? + a;
    Some(out[a..b].to_string())
}

#[cfg(not(target_arch = "wasm32"))]
pub use process::*;

#[cfg(not(target_arch = "wasm32"))]
mod process {
    use super::*;
    use std::collections::HashMap;
    use std::process::{Command, Stdio};
    use std::sync::{Mutex, OnceLock};

    /// `wsl.exe` (or `NOTEPADEX_WSL`, for the tests), with no console window
    /// flashing up.
    pub fn wsl_exe() -> Command {
        let program = std::env::var_os("NOTEPADEX_WSL").filter(|p| !p.is_empty());
        #[allow(unused_mut)]
        let mut c = Command::new(program.unwrap_or_else(|| "wsl.exe".into()));
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            c.creation_flags(CREATE_NO_WINDOW);
        }
        c
    }

    /// The installed distros (`wsl.exe --list --quiet`), the default one
    /// first. Empty without WSL. Asked once.
    pub fn distros() -> Vec<String> {
        static LIST: OnceLock<Vec<String>> = OnceLock::new();
        LIST.get_or_init(|| {
            if !cfg!(windows) {
                return Vec::new();
            }
            wsl_exe()
                .args(["--list", "--quiet"])
                .stdin(Stdio::null())
                .stderr(Stdio::null())
                .output()
                .ok()
                .filter(|o| o.status.success())
                .map(|o| parse_list(&o.stdout))
                .unwrap_or_default()
        })
        .clone()
    }

    const START: &str = "__NEX_PATH_START__";
    const END: &str = "__NEX_PATH_END__";

    /// The `PATH` of the user's interactive login shell in `distro`: what
    /// a terminal there has, `~/.cargo/bin`, nvm's node and `~/go/bin`
    /// included. A program started by `wsl.exe` without a shell gets only
    /// the system's. Asked once a distro.
    pub fn login_path(distro: &str) -> Option<String> {
        static CACHE: OnceLock<Mutex<HashMap<String, Option<String>>>> = OnceLock::new();
        let cache = CACHE.get_or_init(Default::default);
        if let Some(p) = cache.lock().unwrap_or_else(|e| e.into_inner()).get(distro) {
            return p.clone();
        }
        let script = format!(
            r#"exec "${{SHELL:-/bin/sh}}" -lic 'printf "\n{START}%s{END}\n" "$PATH"' </dev/null"#
        );
        let path = wsl_exe()
            .args(["-d", distro, "-e", "sh", "-c", &script])
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output()
            .ok()
            .and_then(|o| parse_marked(&String::from_utf8_lossy(&o.stdout), START, END))
            .filter(|p| !p.is_empty());
        cache
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(distro.to_string(), path.clone());
        path
    }

    /// A command that runs `program args` in `distro`, in folder `cwd` (a
    /// Linux path), with the login shell's `PATH` and `env`.
    pub fn command(
        distro: &str,
        cwd: Option<&str>,
        program: &str,
        args: &[String],
        env: &[(String, String)],
    ) -> Command {
        let mut c = wsl_exe();
        c.args(["-d", distro]);
        if let Some(dir) = cwd {
            c.args(["--cd", dir]);
        }
        c.args(["-e", "env"]);
        if let Some(p) = login_path(distro) {
            c.arg(format!("PATH={p}"));
        }
        for (k, v) in env {
            c.arg(format!("{k}={v}"));
        }
        c.arg(program).args(args);
        c
    }

    /// Says who git has to run as in the current folder: the owner of the
    /// repository it is in, of the folder itself where there is none. Says
    /// nothing unless started by root, for a folder that is not root's:
    /// only root may become another user, and that takes rights away.
    pub(super) const OWNER: &str = r#"[ "$(id -u)" = 0 ] || exit 0
here=$(pwd -P); top=$here; d=$here
while :; do
if [ -e "$d/.git" ]; then top=$d; break; fi
[ -n "$d" ] || break
d=${d%/*}
done
u=$(stat -c %U "${top:-/}") || exit 1
case $u in root|UNKNOWN) ;; *) echo "$u" ;; esac"#;

    /// (distro, folder) -> the user git runs as there.
    type Owners = HashMap<(String, String), Option<String>>;

    fn owners() -> std::sync::MutexGuard<'static, Owners> {
        static CACHE: OnceLock<Mutex<Owners>> = OnceLock::new();
        let cache = CACHE.get_or_init(Default::default);
        cache.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The user to run git as in `dir` (a Linux path) of `distro`, where
    /// that is not the distro's default one. Many distros start as root, and
    /// git refuses a repository that belongs to someone else ("dubious
    /// ownership"); what root commits, the owner could not change later.
    /// Asked once a folder, until [`forget_owners`].
    pub fn owner(distro: &str, dir: &str) -> Option<String> {
        let key = (distro.to_string(), dir.to_string());
        if let Some(u) = owners().get(&key) {
            return u.clone();
        }
        let out = wsl_exe()
            .args(["-d", distro, "--cd", dir, "-e", "sh", "-c", OWNER])
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output()
            .ok()
            .filter(|o| o.status.success())?;
        let user = String::from_utf8_lossy(&out.stdout).trim().to_string();
        let user = Some(user).filter(|u| !u.is_empty());
        owners().insert(key, user.clone());
        user
    }

    /// Forgets what [`owner`] found: a folder may have been given to
    /// another user.
    pub fn forget_owners() {
        owners().clear();
    }

    /// (distro, program) -> where it is.
    type Found = HashMap<(String, String), Option<String>>;

    /// Where `name` is in `distro` (`command -v` in the login shell's
    /// `PATH`), as a Linux path. Programs of Windows (`/mnt/c/...`) do not
    /// count: they would see Windows paths.
    pub fn which(distro: &str, name: &str) -> Option<String> {
        static CACHE: OnceLock<Mutex<Found>> = OnceLock::new();
        let cache = CACHE.get_or_init(Default::default);
        let key = (distro.to_string(), name.to_string());
        if let Some(p) = cache.lock().unwrap_or_else(|e| e.into_inner()).get(&key) {
            return p.clone();
        }
        let found = command(
            distro,
            None,
            "sh",
            &["-c".into(), r#"command -v "$0""#.into(), name.into()],
            &[],
        )
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .filter(|p| p.starts_with('/') && !p.starts_with("/mnt/"));
        cache
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(key, found.clone());
        found
    }
}

/// A browser has no WSL.
#[cfg(target_arch = "wasm32")]
pub fn which(_distro: &str, _name: &str) -> Option<String> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The script [`owner`] runs in a distro, run here.
    #[cfg(target_os = "linux")]
    #[test]
    fn the_owner_of_a_repository() {
        use std::process::Command;
        let dir = std::env::temp_dir().join(format!("nex-wsl-owner-{}", std::process::id()));
        let (repo, plain) = (dir.join("a repo"), dir.join("plain"));
        std::fs::create_dir_all(repo.join(".git")).unwrap();
        std::fs::create_dir_all(repo.join("LaTeX")).unwrap();
        std::fs::create_dir_all(&plain).unwrap();
        let ask = |d: &Path| {
            let mut c = Command::new("sh");
            let out = c.args(["-c", OWNER]).current_dir(d).output().unwrap();
            assert!(out.status.success(), "{out:?}");
            String::from_utf8(out.stdout).unwrap().trim().to_string()
        };
        assert_eq!(ask(&plain), "");
        assert_eq!(ask(Path::new("/")), "");
        // (only root can give a folder away)
        let mut chown = Command::new("chown");
        chown.arg("daemon").arg(&repo).arg(repo.join(".git"));
        if chown.output().is_ok_and(|o| o.status.success()) {
            assert_eq!(ask(&repo), "daemon");
            // a folder of root's inside it
            assert_eq!(ask(&repo.join("LaTeX")), "daemon");
            assert_eq!(ask(&plain), "");
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn splits_wsl_paths() {
        let (d, p) = split(Path::new(r"\\wsl.localhost\Ubuntu\home\me\a.txt")).unwrap();
        assert_eq!(d, Distro::new("Ubuntu"));
        assert_eq!(p, "/home/me/a.txt");
        let (d, p) = split(Path::new(r"\\wsl$\Debian\etc")).unwrap();
        assert_eq!(
            (d.host.as_str(), d.name.as_str(), p.as_str()),
            ("wsl$", "Debian", "/etc")
        );
        let (d, p) = split(Path::new(r"\\?\UNC\WSL.LOCALHOST\Ubuntu-22.04\x\y")).unwrap();
        assert_eq!((d.name.as_str(), p.as_str()), ("Ubuntu-22.04", "/x/y"));
        let (_, p) = split(Path::new("//wsl.localhost/Ubuntu")).unwrap();
        assert_eq!(p, "/");
        assert!(split(Path::new(r"\\server\share\x")).is_none());
        assert!(split(Path::new(r"C:\x")).is_none());
        assert!(split(Path::new("/home/me")).is_none());
        assert!(split(Path::new(r"\\wsl.localhost\")).is_none());
    }

    #[test]
    fn windows_and_linux_paths() {
        let d = Distro::new("Ubuntu");
        assert_eq!(
            d.windows_path("/home/me/a.rs"),
            PathBuf::from(r"\\wsl.localhost\Ubuntu\home\me\a.rs")
        );
        assert_eq!(
            d.windows_path("/"),
            PathBuf::from(r"\\wsl.localhost\Ubuntu")
        );
        assert_eq!(d.windows_path("/mnt/c/src/x"), PathBuf::from(r"C:\src\x"));
        assert_eq!(d.windows_path("/mnt/d"), PathBuf::from(r"D:\"));
        assert_eq!(
            d.windows_path("/mnt/wsl/x"),
            PathBuf::from(r"\\wsl.localhost\Ubuntu\mnt\wsl\x")
        );
        assert_eq!(
            linux_path(&d, Path::new(r"\\wsl$\ubuntu\home\me")).as_deref(),
            Some("/home/me")
        );
        assert_eq!(
            linux_path(&d, Path::new(r"C:\src\x.c")).as_deref(),
            Some("/mnt/c/src/x.c")
        );
        assert_eq!(
            linux_path(&d, Path::new(r"\\?\D:\")).as_deref(),
            Some("/mnt/d")
        );
        assert_eq!(linux_path(&d, Path::new(r"\\wsl$\Debian\x")), None);
        assert_eq!(linux_path(&d, Path::new(r"\\server\share")), None);
        assert_eq!(
            normalize(Path::new(r"\\?\UNC\wsl.localhost\Ubuntu\home\a")),
            PathBuf::from(r"\\wsl.localhost\Ubuntu\home\a")
        );
        assert_eq!(normalize(Path::new(r"C:\a")), PathBuf::from(r"C:\a"));
        assert_eq!(d.uri_prefix(), "file://wsl.localhost/Ubuntu");
        let old = Distro {
            host: "wsl$".into(),
            name: "Ubuntu 24".into(),
        };
        assert_eq!(old.uri_prefix(), "file://wsl%24/Ubuntu%2024");
    }

    #[test]
    fn distro_list() {
        let utf16: Vec<u8> = "\u{feff}Ubuntu\r\nDebian\r\n\r\n"
            .encode_utf16()
            .flat_map(u16::to_le_bytes)
            .collect();
        assert_eq!(parse_list(&utf16), vec!["Ubuntu", "Debian"]);
        assert_eq!(parse_list(b"Alpine\n"), vec!["Alpine"]);
        assert_eq!(
            parse_marked("motd\n__S__/usr/bin:/bin__E__\n", "__S__", "__E__").as_deref(),
            Some("/usr/bin:/bin")
        );
    }
}
