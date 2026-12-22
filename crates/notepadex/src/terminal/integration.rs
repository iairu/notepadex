//! Shell integration: the shells NotepadEX knows are started with a small
//! script that marks each prompt, command and result in the output
//! (crate::terminal::screen reads the marks). The user's own startup files
//! are read as ever. Other shells, and those of WSL and of servers, are
//! marked when they do it themselves, as fish 4 does.

use std::path::{Path, PathBuf};

const BASH: &str = include_str!("shell/integration.bash");
const ZSH: &str = include_str!("shell/integration.zsh");
const FISH: &str = include_str!("shell/integration.fish");
const POWERSHELL: &str = include_str!("shell/integration.ps1");

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Start {
    pub argv: Vec<String>,
    pub env: Vec<(String, String)>,
}

/// Writes a script where the shell can read it.
fn script(dir: &Path, name: &str, text: &str) -> Option<PathBuf> {
    let path = dir.join(name);
    if std::fs::read_to_string(&path).is_ok_and(|t| t == text) {
        return Some(path);
    }
    std::fs::create_dir_all(path.parent()?).ok()?;
    std::fs::write(&path, text).ok()?;
    Some(path)
}

/// How to start `argv` marked, with the scripts in `dir`. None when it is
/// not a shell known here, or is given more than the usual options (a
/// command to run).
pub fn start(argv: &[String], dir: &Path, var: impl Fn(&str) -> Option<String>) -> Option<Start> {
    let (program, args) = argv.split_first()?;
    let only = |known: &[&str]| {
        args.iter()
            .all(|a| known.iter().any(|k| k.eq_ignore_ascii_case(a)))
    };
    let mut s = Start {
        argv: vec![program.clone()],
        env: Vec::new(),
    };
    match crate::shells::program_key(program).as_str() {
        "bash" if only(&["-i", "-l", "--login"]) => {
            let file = script(dir, "integration.bash", BASH)?;
            s.argv.push("--init-file".into());
            // Git Bash takes C:/x
            s.argv.push(file.to_string_lossy().replace('\\', "/"));
            s.argv.push("-i".into());
            if args.iter().any(|a| a != "-i") {
                // a login shell reads no init file: the script does what
                // it would
                s.env.push(("NEX_SHELL_LOGIN".into(), "1".into()));
            }
        }
        "zsh" if only(&["-i", "-l", "--login"]) => {
            script(dir, "zsh/.zshenv", ZSH)?;
            s.argv.extend(args.iter().cloned());
            if let Some(z) = var("ZDOTDIR") {
                s.env.push(("NEX_ZDOTDIR".into(), z));
            }
            let z = dir.join("zsh").to_string_lossy().into_owned();
            s.env.push(("ZDOTDIR".into(), z));
        }
        "fish" if only(&["-i", "-l", "--login"]) => {
            let file = script(dir, "integration.fish", FISH)?;
            s.argv.extend(args.iter().cloned());
            s.argv.push("--init-command".into());
            let file = file.to_string_lossy().replace('\\', "\\\\");
            s.argv
                .push(format!("source '{}'", file.replace('\'', "\\'")));
        }
        "pwsh" | "powershell" if only(&["-NoLogo", "-NoExit"]) => {
            let file = script(dir, "integration.ps1", POWERSHELL)?;
            s.argv.push("-NoLogo".into());
            s.argv.push("-NoExit".into());
            s.argv.push("-Command".into());
            // read as text: Windows PowerShell runs no script files unless
            // it is told to
            s.argv.push(format!(
                "try {{ . ([ScriptBlock]::Create([IO.File]::ReadAllText('{}'))) }} catch {{ }}",
                file.to_string_lossy().replace('\'', "''")
            ));
        }
        "cmd" if args.is_empty() => {
            let prompt = var("PROMPT").unwrap_or_else(|| "$P$G".into());
            s.env.push((
                "PROMPT".into(),
                format!("$e]133;D$e\\$e]9;9;$P$e\\$e]133;A$e\\{prompt}$e]133;B$e\\"),
            ));
        }
        _ => return None,
    }
    Some(s)
}

/// Where the scripts go.
pub fn dir() -> PathBuf {
    crate::app::local_config_dir()
        .join("terminal")
        .join("shell")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn argv(s: &[&str]) -> Vec<String> {
        s.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn known_shells_only() {
        let dir = std::env::temp_dir().join(format!("nex-integration-{}", std::process::id()));
        let none = |_: &str| None;
        let s = start(&argv(&["/bin/bash"]), &dir, none).unwrap();
        assert_eq!(s.argv[1], "--init-file");
        assert!(s.env.is_empty());
        let git = r"C:\Program Files\Git\bin\bash.exe";
        let s = start(&argv(&[git, "--login", "-i"]), &dir, none).unwrap();
        assert_eq!(s.env[0].0, "NEX_SHELL_LOGIN");
        assert!(start(&argv(&["bash", "-c", "ls"]), &dir, none).is_none());
        assert!(start(&argv(&["/bin/sh"]), &dir, none).is_none());
        let s = start(&argv(&["zsh"]), &dir, |_| Some("/z".into())).unwrap();
        assert_eq!(s.env[0], ("NEX_ZDOTDIR".into(), "/z".into()));
        assert!(dir.join("zsh/.zshenv").is_file());
        let s = start(&argv(&["cmd.exe"]), &dir, none).unwrap();
        assert!(s.env[0].1.contains("$P$G$e]133;B"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
