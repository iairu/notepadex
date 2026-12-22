//! Beyond Notepad++: the shells a new terminal can run, offered in a list
//! when the terminal opens (crate::terminal). On Windows these are the
//! profiles of Windows Terminal (PowerShell, Command Prompt, Azure Cloud
//! Shell, the WSL distros...), then the shells found on the machine that
//! Windows Terminal does not list (PowerShell 7, Git Bash, WSL distros).
//! Elsewhere they are `$SHELL` and the login shells of `/etc/shells`.

// Windows Terminal's profiles are only read on Windows; the tests read
// them everywhere.
#![cfg_attr(not(windows), allow(dead_code))]

use std::path::Path;
#[cfg(windows)]
use std::path::PathBuf;

/// A shell a terminal can start.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Shell {
    /// As the list shows it: `PowerShell`, `Ubuntu`...
    pub name: String,
    pub kind: Kind,
    /// Windows Terminal's default profile, or `$SHELL`.
    pub default: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Kind {
    /// A program in the terminal: its command line split into words.
    Program(Vec<String>),
    /// The login shell of a WSL distro (`None`: the default distro).
    Wsl(Option<String>),
    /// Started in a Windows Terminal window of its own, as NotepadEX
    /// cannot run it: Azure Cloud Shell, which needs Windows Terminal's
    /// own connector.
    External(Vec<String>),
}

impl Shell {
    /// The command shown beside the name.
    pub fn detail(&self) -> String {
        match &self.kind {
            Kind::Program(argv) => argv.join(" "),
            Kind::Wsl(Some(d)) => format!("wsl.exe -d {d}"),
            Kind::Wsl(None) => "wsl.exe".into(),
            Kind::External(_) => "Opens in Windows Terminal".into(),
        }
    }

    /// What tells two entries for the same shell apart: the program's
    /// name, or the distro's.
    fn key(&self) -> String {
        match &self.kind {
            Kind::Program(argv) => argv.first().map(|p| program_key(p)).unwrap_or_default(),
            Kind::Wsl(d) => format!("wsl:{}", d.as_deref().unwrap_or("").to_lowercase()),
            Kind::External(_) => format!("ext:{}", self.name.to_lowercase()),
        }
    }
}

/// `C:\Program Files\PowerShell\7\pwsh.exe` -> `pwsh`.
pub fn program_key(p: &str) -> String {
    let base = p.rsplit(['\\', '/']).next().unwrap_or(p).to_lowercase();
    base.strip_suffix(".exe").unwrap_or(&base).to_string()
}

/// The shells of this machine, the default one marked; never empty.
pub fn detect() -> Vec<Shell> {
    let mut list = if cfg!(windows) {
        windows()
    } else {
        unix(
            std::env::var("SHELL").ok().as_deref(),
            &std::fs::read_to_string("/etc/shells").unwrap_or_default(),
            |p| Path::new(p).is_file(),
        )
    };
    if list.is_empty() {
        list.push(Shell {
            name: if cfg!(windows) {
                "Windows PowerShell".into()
            } else {
                "sh".into()
            },
            kind: Kind::Program(vec![if cfg!(windows) {
                "powershell.exe".into()
            } else {
                "/bin/sh".into()
            }]),
            default: true,
        });
    }
    if !list.iter().any(|s| s.default) {
        list[0].default = true;
    }
    list
}

/// `$SHELL` first, then the other shells of `/etc/shells` that exist, one
/// of each name.
fn unix(shell: Option<&str>, etc_shells: &str, exists: impl Fn(&str) -> bool) -> Vec<Shell> {
    let mut list: Vec<Shell> = Vec::new();
    let mut add = |path: &str, default: bool| {
        if path.is_empty() || !exists(path) {
            return;
        }
        let name = program_key(path);
        if matches!(name.as_str(), "nologin" | "false" | "true")
            || list.iter().any(|s| s.key() == name)
        {
            return;
        }
        list.push(Shell {
            name,
            kind: Kind::Program(vec![path.to_string()]),
            default,
        });
    };
    if let Some(sh) = shell {
        add(sh, true);
    }
    for line in etc_shells.lines() {
        let line = line.trim();
        if line.starts_with('/') {
            add(line, false);
        }
    }
    list
}

#[cfg(windows)]
fn env(name: &str) -> Option<String> {
    std::env::var(name).ok().filter(|v| !v.is_empty())
}

/// Windows Terminal's profiles, then the shells it does not list.
#[cfg(windows)]
fn windows() -> Vec<Shell> {
    let pwsh = find_pwsh();
    let mut list = wt_settings()
        .and_then(|text| from_windows_terminal(&text, pwsh.as_deref()))
        .unwrap_or_default();
    let mut found = Vec::new();
    if let Some(p) = &pwsh {
        found.push(Shell {
            name: "PowerShell".into(),
            kind: Kind::Program(vec![p.clone(), "-NoLogo".into()]),
            default: false,
        });
    }
    found.push(Shell {
        name: "Windows PowerShell".into(),
        kind: Kind::Program(vec!["powershell.exe".into(), "-NoLogo".into()]),
        default: false,
    });
    found.push(Shell {
        name: "Command Prompt".into(),
        kind: Kind::Program(vec!["cmd.exe".into()]),
        default: false,
    });
    for root in [
        env("ProgramFiles"),
        env("ProgramW6432"),
        env("LOCALAPPDATA").map(|l| format!(r"{l}\Programs")),
    ]
    .into_iter()
    .flatten()
    {
        let bash = PathBuf::from(&root).join(r"Git\bin\bash.exe");
        if bash.is_file() {
            found.push(Shell {
                name: "Git Bash".into(),
                kind: Kind::Program(vec![
                    bash.to_string_lossy().into_owned(),
                    "--login".into(),
                    "-i".into(),
                ]),
                default: false,
            });
            break;
        }
    }
    for d in nex_core::wsl::distros() {
        found.push(Shell {
            name: d.clone(),
            kind: Kind::Wsl(Some(d)),
            default: false,
        });
    }
    // Git Bash and WSL's bash are told apart by the path
    let git_bash = |s: &Shell| matches!(&s.kind, Kind::Program(a) if a.first().is_some_and(|p| p.to_lowercase().contains(r"\git\")));
    for s in found {
        let dup = list
            .iter()
            .any(|x| x.key() == s.key() && (s.key() != "bash" || git_bash(x) == git_bash(&s)));
        if !dup {
            list.push(s);
        }
    }
    list
}

#[cfg(not(windows))]
fn windows() -> Vec<Shell> {
    Vec::new()
}

/// PowerShell 7: where it installs, else on the `PATH`.
#[cfg(windows)]
fn find_pwsh() -> Option<String> {
    for root in [env("ProgramFiles"), env("ProgramW6432")]
        .into_iter()
        .flatten()
    {
        for v in ["7", "7-preview"] {
            let p = PathBuf::from(&root)
                .join("PowerShell")
                .join(v)
                .join("pwsh.exe");
            if p.is_file() {
                return Some(p.to_string_lossy().into_owned());
            }
        }
    }
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path)
        .map(|d| d.join("pwsh.exe"))
        .find(|p| p.is_file())
        .map(|p| p.to_string_lossy().into_owned())
}

/// The settings of Windows Terminal: the Store's, the Preview's, then
/// the one of an unpackaged install (winget, Scoop).
#[cfg(windows)]
fn wt_settings() -> Option<String> {
    let local = PathBuf::from(env("LOCALAPPDATA")?);
    [
        r"Packages\Microsoft.WindowsTerminal_8wekyb3d8bbwe\LocalState\settings.json",
        r"Packages\Microsoft.WindowsTerminalPreview_8wekyb3d8bbwe\LocalState\settings.json",
        r"Microsoft\Windows Terminal\settings.json",
    ]
    .iter()
    .find_map(|p| std::fs::read_to_string(local.join(p)).ok())
}

/// The profiles of a Windows Terminal `settings.json` that are not hidden,
/// in its order, its default marked. A profile Windows Terminal makes
/// itself has no command line: WSL distros, PowerShell 7 (`pwsh`, when
/// found) and Azure Cloud Shell get theirs here; the others are left out.
pub fn from_windows_terminal(text: &str, pwsh: Option<&str>) -> Option<Vec<Shell>> {
    let v: serde_json::Value = serde_json::from_str(&strip_jsonc(text)).ok()?;
    let default = v
        .get("defaultProfile")
        .and_then(|d| d.as_str())
        .unwrap_or("");
    let profiles = v.get("profiles")?;
    let list = profiles
        .get("list")
        .or(Some(profiles))
        .and_then(|l| l.as_array())?;
    let mut out = Vec::new();
    for p in list {
        let s = |k: &str| p.get(k).and_then(|x| x.as_str()).unwrap_or("");
        if p.get("hidden").and_then(|h| h.as_bool()) == Some(true) {
            continue;
        }
        let name = s("name").to_string();
        if name.is_empty() {
            continue;
        }
        let kind = if !s("commandline").is_empty() {
            let argv = split_command_line(&expand_env(s("commandline")));
            wsl_kind(&argv).unwrap_or(Kind::Program(argv))
        } else {
            match s("source") {
                "Windows.Terminal.Wsl" => Kind::Wsl(Some(name.clone())),
                "Windows.Terminal.PowershellCore" => match pwsh {
                    Some(p) => Kind::Program(vec![p.to_string(), "-NoLogo".into()]),
                    None => continue,
                },
                "Windows.Terminal.Azure" => {
                    Kind::External(vec!["wt.exe".into(), "-p".into(), name.clone()])
                }
                _ => continue,
            }
        };
        let guid = s("guid");
        out.push(Shell {
            default: (!guid.is_empty() && guid.eq_ignore_ascii_case(default))
                || (!default.is_empty() && name == default),
            name,
            kind,
        });
    }
    Some(out)
}

/// `wsl.exe [-d X | --distribution X] [~]`: the shell of distro X, which
/// the terminal then starts in the document's folder.
fn wsl_kind(argv: &[String]) -> Option<Kind> {
    if program_key(argv.first()?) != "wsl" {
        return None;
    }
    let mut distro = None;
    let mut rest = argv[1..].iter();
    while let Some(a) = rest.next() {
        match a.as_str() {
            "-d" | "--distribution" => distro = Some(rest.next()?.clone()),
            "~" => {}
            "--cd" if rest.next().is_some_and(|d| d == "~") => {}
            _ => return None,
        }
    }
    Some(Kind::Wsl(distro))
}

/// `%SystemRoot%\x` with the variable's value; unknown ones kept.
fn expand_env(s: &str) -> String {
    let mut out = String::new();
    let mut rest = s;
    while let Some(i) = rest.find('%') {
        out.push_str(&rest[..i]);
        let after = &rest[i + 1..];
        match after.find('%') {
            Some(j) if j > 0 => {
                let name = &after[..j];
                match std::env::var(name) {
                    Ok(v) => out.push_str(&v),
                    Err(_) => {
                        out.push('%');
                        out.push_str(name);
                        out.push('%');
                    }
                }
                rest = &after[j + 1..];
            }
            _ => {
                out.push('%');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

/// A Windows command line in words: spaces part them, double quotes
/// group them, `\"` is a quote.
pub fn split_command_line(s: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut word = String::new();
    let mut quoted = false;
    let mut any = false;
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\\' if chars.peek() == Some(&'"') => {
                word.push('"');
                chars.next();
                any = true;
            }
            '"' => {
                quoted = !quoted;
                any = true;
            }
            c if c.is_whitespace() && !quoted => {
                if any {
                    out.push(std::mem::take(&mut word));
                    any = false;
                }
            }
            c => {
                word.push(c);
                any = true;
            }
        }
    }
    if any {
        out.push(word);
    }
    out
}

/// JSON with comments and trailing commas, as Windows Terminal writes its
/// settings, made plain JSON.
pub fn strip_jsonc(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    let mut in_str = false;
    while i < b.len() {
        let c = b[i];
        if in_str {
            out.push(c);
            if c == b'\\' && i + 1 < b.len() {
                out.push(b[i + 1]);
                i += 1;
            } else if c == b'"' {
                in_str = false;
            }
            i += 1;
            continue;
        }
        match c {
            b'"' => {
                in_str = true;
                out.push(c);
                i += 1;
            }
            b'/' if b.get(i + 1) == Some(&b'/') => {
                while i < b.len() && b[i] != b'\n' {
                    i += 1;
                }
            }
            b'/' if b.get(i + 1) == Some(&b'*') => {
                i += 2;
                while i < b.len() && !(b[i] == b'*' && b.get(i + 1) == Some(&b'/')) {
                    i += 1;
                }
                i += 2;
            }
            b',' => {
                // a comma before `}` or `]` (comments between) goes
                let mut j = i + 1;
                loop {
                    while j < b.len() && b[j].is_ascii_whitespace() {
                        j += 1;
                    }
                    if b.get(j) == Some(&b'/') && b.get(j + 1) == Some(&b'/') {
                        while j < b.len() && b[j] != b'\n' {
                            j += 1;
                        }
                    } else if b.get(j) == Some(&b'/') && b.get(j + 1) == Some(&b'*') {
                        j += 2;
                        while j < b.len() && !(b[j] == b'*' && b.get(j + 1) == Some(&b'/')) {
                            j += 1;
                        }
                        j += 2;
                    } else {
                        break;
                    }
                }
                if !matches!(b.get(j), Some(b'}') | Some(b']')) {
                    out.push(c);
                }
                i += 1;
            }
            _ => {
                out.push(c);
                i += 1;
            }
        }
    }
    String::from_utf8(out).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    const WT: &str = r#"
    // This file was initially generated by Windows Terminal
    {
        "$schema": "https://aka.ms/terminal-profiles-schema",
        "defaultProfile": "{61c54bbd-c2c6-5271-96e7-009a87ff44bf}",
        "profiles": {
            "defaults": {},
            "list": [
                {
                    // Make changes here to the powershell.exe profile.
                    "guid": "{61c54bbd-c2c6-5271-96e7-009a87ff44bf}",
                    "name": "Windows PowerShell",
                    "commandline": "%SystemRoot%\\System32\\WindowsPowerShell\\v1.0\\powershell.exe",
                    "hidden": false
                },
                {
                    "guid": "{0caa0dad-35be-5f56-a8ff-afceeeaa6101}",
                    "name": "Command Prompt",
                    "commandline": "%SystemRoot%\\System32\\cmd.exe",
                    "hidden": false,
                },
                {
                    "guid": "{b453ae62-4e3d-5e58-b989-0a998ec441b8}",
                    "hidden": false,
                    "name": "Azure Cloud Shell",
                    "source": "Windows.Terminal.Azure"
                },
                {
                    "guid": "{a5a97cb8-8961-5535-816d-772efe0c6a3f}",
                    "hidden": false,
                    "name": "archlinux",
                    "source": "Windows.Terminal.Wsl"
                },
                {
                    "guid": "{07b52e3e-de2c-5db4-bd2d-ba144ed6c273}",
                    "hidden": true,
                    "name": "Ubuntu-20.04",
                    "source": "Windows.Terminal.Wsl"
                },
                {
                    "name": "Debian (custom)",
                    "commandline": "wsl.exe -d Debian"
                },
                { "name": "Dev shell", "source": "Windows.Terminal.VisualStudio" },
                { "name": "PowerShell", "source": "Windows.Terminal.PowershellCore" },
            ]
        },
        /* schemes */
        "schemes": [],
    }
    "#;

    #[test]
    fn windows_terminal_profiles() {
        let list = from_windows_terminal(WT, None).expect("parsed");
        let names: Vec<_> = list.iter().map(|s| s.name.as_str()).collect();
        assert_eq!(
            names,
            [
                "Windows PowerShell",
                "Command Prompt",
                "Azure Cloud Shell",
                "archlinux",
                "Debian (custom)"
            ]
        );
        assert!(list[0].default && !list[1].default);
        assert!(
            matches!(&list[1].kind, Kind::Program(a) if a.len() == 1 && a[0].ends_with(r"\System32\cmd.exe"))
        );
        assert!(matches!(&list[2].kind, Kind::External(_)));
        assert_eq!(list[3].kind, Kind::Wsl(Some("archlinux".into())));
        assert_eq!(list[4].kind, Kind::Wsl(Some("Debian".into())));

        let with_pwsh = from_windows_terminal(WT, Some(r"C:\PS\pwsh.exe")).expect("parsed");
        assert_eq!(
            with_pwsh.last().map(|s| s.name.as_str()),
            Some("PowerShell")
        );
    }

    #[test]
    fn command_lines() {
        assert_eq!(
            split_command_line(r#""C:\Program Files\Git\bin\bash.exe" --login -i"#),
            [r"C:\Program Files\Git\bin\bash.exe", "--login", "-i"]
        );
        assert_eq!(
            split_command_line(r#"cmd /k "echo \"hi\"""#),
            ["cmd", "/k", r#"echo "hi""#]
        );
        assert_eq!(expand_env("%NEX_NOT_SET%\\x"), "%NEX_NOT_SET%\\x");
        assert_eq!(
            wsl_kind(&split_command_line("wsl.exe")),
            Some(Kind::Wsl(None))
        );
        assert_eq!(wsl_kind(&split_command_line("wsl -e htop")), None);
    }

    #[test]
    fn unix_shells() {
        let etc = "# /etc/shells\n/bin/sh\n/bin/bash\n/usr/bin/bash\n/usr/bin/zsh\n/usr/sbin/nologin\n/usr/bin/fish\n";
        let list = unix(Some("/usr/bin/zsh"), etc, |p| p != "/usr/bin/fish");
        let names: Vec<_> = list.iter().map(|s| s.name.as_str()).collect();
        assert_eq!(names, ["zsh", "sh", "bash"]);
        assert!(list[0].default);
    }
}
