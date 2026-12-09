//! Finding server programs, and installing the ones a package manager can
//! fetch (the way zedex downloads its servers, but through the user's own
//! npm, go, cargo, dotnet, pip or gem).

use crate::servers::{Install, ServerSpec};
use std::path::{Path, PathBuf};
use std::process::Command;

fn home() -> Option<PathBuf> {
    std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" })
        .filter(|h| !h.is_empty())
        .map(PathBuf::from)
}

/// Directories searched after `PATH`: where the package managers put
/// programs, which a desktop launch often leaves out of `PATH`.
fn extra_dirs(install_dir: Option<&Path>, id: &str) -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Some(d) = install_dir {
        dirs.push(d.join(id).join("node_modules").join(".bin"));
        dirs.push(d.join(id).join("bin"));
    }
    if let Some(gopath) = std::env::var_os("GOPATH") {
        dirs.push(PathBuf::from(gopath).join("bin"));
    }
    if let Some(h) = home() {
        dirs.push(h.join("go").join("bin"));
        dirs.push(h.join(".cargo").join("bin"));
        dirs.push(h.join(".dotnet").join("tools"));
        dirs.push(h.join(".local").join("bin"));
        dirs.push(h.join(".ghcup").join("bin"));
        if cfg!(target_os = "macos") {
            dirs.push(PathBuf::from("/opt/homebrew/bin"));
            dirs.push(PathBuf::from("/usr/local/bin"));
        }
    }
    dirs
}

/// The program `name` from `PATH` or the install directories.
pub fn which(name: &str, install_dir: Option<&Path>, id: &str) -> Option<PathBuf> {
    let p = Path::new(name);
    if p.is_absolute() {
        return p.is_file().then(|| p.to_path_buf());
    }
    let exts: Vec<String> = if cfg!(windows) {
        let pathext = std::env::var("PATHEXT").unwrap_or_else(|_| ".EXE;.CMD;.BAT".into());
        std::iter::once(String::new())
            .chain(pathext.split(';').map(|e| e.to_ascii_lowercase()))
            .collect()
    } else {
        vec![String::new()]
    };
    let path = std::env::var_os("PATH").unwrap_or_default();
    std::env::split_paths(&path)
        .chain(extra_dirs(install_dir, id))
        .flat_map(|d| exts.iter().map(move |e| d.join(format!("{name}{e}"))))
        .find(|c| c.is_file())
}

/// The command line that installs `spec`, if one can.
pub fn install_command(spec: &ServerSpec, install_dir: &Path) -> Option<(String, Vec<String>)> {
    let s = |x: &str| x.to_string();
    let prefix = install_dir.join(spec.id).to_string_lossy().into_owned();
    Some(match spec.install {
        Install::Npm(packages) => {
            let mut args = vec![
                s("install"),
                s("--no-fund"),
                s("--no-audit"),
                s("--prefix"),
                prefix,
            ];
            args.extend(packages.iter().map(|p| s(p)));
            (s("npm"), args)
        }
        Install::Go(module) => (s("go"), vec![s("install"), format!("{module}@latest")]),
        Install::Cargo(krate) => (s("cargo"), vec![s("install"), s("--locked"), s(krate)]),
        Install::Dotnet(tool) => (
            s("dotnet"),
            vec![s("tool"), s("install"), s("--global"), s(tool)],
        ),
        Install::Pip(package) => (
            s(if cfg!(windows) { "python" } else { "python3" }),
            vec![s("-m"), s("pip"), s("install"), s("--user"), s(package)],
        ),
        Install::Gem(gem) => (s("gem"), vec![s("install"), s("--user-install"), s(gem)]),
        Install::Manual => return None,
    })
}

/// Runs the installer of `spec` (blocking); the error carries the tool's
/// output.
pub fn install(spec: &ServerSpec, install_dir: &Path) -> Result<(), String> {
    let (program, args) =
        install_command(spec, install_dir).ok_or_else(|| spec.hint.to_string())?;
    let exe = which(&program, None, spec.id)
        .ok_or_else(|| format!("`{program}` is not installed. {}", spec.hint))?;
    std::fs::create_dir_all(install_dir.join(spec.id)).map_err(|e| e.to_string())?;
    let mut cmd = Command::new(exe);
    cmd.args(&args).current_dir(install_dir.join(spec.id));
    hide_console(&mut cmd);
    let out = cmd.output().map_err(|e| e.to_string())?;
    if out.status.success() {
        Ok(())
    } else {
        let err = String::from_utf8_lossy(&out.stderr);
        let tail: Vec<&str> = err.lines().rev().take(6).collect();
        Err(tail.into_iter().rev().collect::<Vec<_>>().join("\n"))
    }
}

/// No console window flashes up for a server started from the GUI.
pub fn hide_console(cmd: &mut Command) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    let _ = cmd;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn install_lines() {
        let dir = Path::new("/data/lsp");
        let spec = crate::servers::by_id("yaml-language-server").unwrap();
        let (p, a) = install_command(spec, dir).unwrap();
        assert_eq!(p, "npm");
        assert_eq!(a.last().unwrap(), "yaml-language-server");
        // The prefix is the install directory joined with the server id, with
        // the platform's separator ("\\" on Windows).
        let prefix = dir
            .join("yaml-language-server")
            .to_string_lossy()
            .into_owned();
        assert!(a.contains(&prefix));
        assert!(install_command(crate::servers::by_id("clangd").unwrap(), dir).is_none());
        assert!(which("definitely-not-a-program-xyz", None, "x").is_none());
    }
}
