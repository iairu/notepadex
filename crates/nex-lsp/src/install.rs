//! Finding server programs, and installing them the way zedex does:
//! release downloads from GitHub (rust-analyzer, clangd, LuaLS...), npm
//! packages with NotepadEX's own Node.js when none is installed, or the
//! user's go, cargo, dotnet, pip or gem.

use crate::servers::{Download, Install, ServerSpec};
use std::io::Read;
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

/// The file naming the program a download installed, in its folder.
const MARKER: &str = ".nex-program";

/// The program `name` from `PATH` or the install directories; a
/// downloaded server (its folder's marker) comes after `PATH`.
pub fn which(name: &str, install_dir: Option<&Path>, id: &str) -> Option<PathBuf> {
    let p = Path::new(name);
    if p.is_absolute() {
        return p.is_file().then(|| p.to_path_buf());
    }
    find_on_path(name, install_dir, id).or_else(|| {
        let dir = install_dir?.join(id);
        let rel = std::fs::read_to_string(dir.join(MARKER)).ok()?;
        let program = dir.join(rel.trim());
        program.is_file().then_some(program)
    })
}

fn find_on_path(name: &str, install_dir: Option<&Path>, id: &str) -> Option<PathBuf> {
    let names = if cfg!(windows) {
        let pathext = std::env::var("PATHEXT").unwrap_or_default();
        windows_names(name, &pathext)
    } else {
        vec![name.to_string()]
    };
    let path = std::env::var_os("PATH").unwrap_or_default();
    std::env::split_paths(&path)
        .chain(extra_dirs(install_dir, id))
        .flat_map(|d| names.iter().map(move |n| d.join(n)))
        .find(|c| c.is_file())
}

/// The file names to look for on Windows, in `PATHEXT`'s order: `name`
/// itself only when it already ends in an extension `Command` can start,
/// otherwise `name` with each of them (not `.js` or `.vbs`, which need a
/// script host). A bare `npm` or `node_modules\.bin\foo` next to `npm.cmd`
/// is a shell script for Git Bash and WSL, which Windows refuses to start
/// ("not a valid Win32 application", os error 193).
fn windows_names(name: &str, pathext: &str) -> Vec<String> {
    let mut exts: Vec<String> = pathext
        .split(';')
        .map(|e| e.trim().to_ascii_lowercase())
        .filter(|e| [".com", ".exe", ".bat", ".cmd"].contains(&e.as_str()))
        .collect();
    if exts.is_empty() {
        exts = [".com", ".exe", ".bat", ".cmd"].map(String::from).to_vec();
    }
    let lower = name.to_ascii_lowercase();
    if exts.iter().any(|e| lower.ends_with(e.as_str())) {
        vec![name.to_string()]
    } else {
        exts.iter().map(|e| format!("{name}{e}")).collect()
    }
}

/// npm-cli.js beside a Windows `npm.cmd` with its `node.exe`, so npm runs
/// straight from node instead of through `cmd.exe` and its quoting.
fn npm_beside(npm: &Path) -> Option<(PathBuf, PathBuf)> {
    let ext = npm.extension()?.to_string_lossy().to_ascii_lowercase();
    if ext != "cmd" && ext != "bat" {
        return None;
    }
    let dir = npm.parent()?;
    let node = dir.join("node.exe");
    let cli = dir
        .join("node_modules")
        .join("npm")
        .join("bin")
        .join("npm-cli.js");
    (node.is_file() && cli.is_file()).then_some((node, cli))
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
        Install::Manual | Install::GitHub(_) | Install::Url(_) => return None,
    })
}

/// Runs the installer of `spec` (blocking); the error carries the tool's
/// output.
pub fn install(spec: &ServerSpec, install_dir: &Path) -> Result<(), String> {
    match spec.install {
        Install::GitHub(d) => return download(spec.id, d, install_dir, true),
        Install::Url(d) => return download(spec.id, d, install_dir, false),
        _ => {}
    }
    let (program, args) =
        install_command(spec, install_dir).ok_or_else(|| spec.hint.to_string())?;
    let mut path_env = None;
    // node and npm's own script, when npm runs through node
    let mut script = None;
    let exe = match which(&program, None, spec.id) {
        Some(npm) if program == "npm" => match npm_beside(&npm) {
            Some((node, cli)) => {
                path_env = Some(path_with(node.parent().expect("bin dir")));
                script = Some(cli);
                node
            }
            None => npm,
        },
        Some(exe) => exe,
        // no npm: NotepadEX's own Node.js, as zedex brings its own
        None if program == "npm" => {
            let node = ensure_node(install_dir)?;
            path_env = Some(path_with(node.parent().expect("bin dir")));
            script = Some(npm_cli(install_dir).ok_or("npm is missing from Node.js")?);
            node
        }
        None => return Err(format!("`{program}` is not installed. {}", spec.hint)),
    };
    std::fs::create_dir_all(install_dir.join(spec.id)).map_err(|e| e.to_string())?;
    let mut cmd = Command::new(&exe);
    if let Some(script) = script {
        cmd.arg(script);
    }
    cmd.args(&args).current_dir(install_dir.join(spec.id));
    if let Some(p) = path_env {
        cmd.env("PATH", p);
    }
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

/// This machine as release assets name it.
pub fn platform() -> &'static str {
    match (std::env::consts::OS, std::env::consts::ARCH) {
        ("linux", "x86_64") => "linux-x64",
        ("linux", "aarch64") => "linux-arm64",
        ("macos", "x86_64") => "macos-x64",
        ("macos", "aarch64") => "macos-arm64",
        ("windows", "x86_64") => "windows-x64",
        ("windows", "aarch64") => "windows-arm64",
        _ => "other",
    }
}

/// The asset of `d` for this machine.
pub fn asset_for(d: &Download) -> Option<&'static str> {
    let p = platform();
    d.assets
        .iter()
        .find(|(plat, _)| *plat == p)
        .or_else(|| d.assets.iter().find(|(plat, _)| *plat == "any"))
        .map(|(_, a)| *a)
}

/// `*` matches any run of characters.
pub fn glob(pattern: &str, name: &str) -> bool {
    let parts: Vec<&str> = pattern.split('*').collect();
    if parts.len() == 1 {
        return pattern == name;
    }
    let (first, last) = (parts[0], parts[parts.len() - 1]);
    if !name.starts_with(first) || !name.ends_with(last) || name.len() < first.len() + last.len() {
        return false;
    }
    let mut rest = &name[first.len()..name.len() - last.len()];
    for mid in &parts[1..parts.len() - 1] {
        match rest.find(mid) {
            Some(i) => rest = &rest[i + mid.len()..],
            None => return false,
        }
    }
    true
}

fn agent() -> ureq::Agent {
    ureq::AgentBuilder::new()
        .timeout_connect(std::time::Duration::from_secs(20))
        .timeout_read(std::time::Duration::from_secs(120))
        .user_agent(concat!("NotepadEX/", env!("CARGO_PKG_VERSION")))
        .try_proxy_from_env(true)
        .build()
}

fn get(url: &str) -> Result<Vec<u8>, String> {
    let resp = agent().get(url).call().map_err(|e| format!("{url}: {e}"))?;
    let mut body = Vec::new();
    resp.into_reader()
        .take(1 << 30)
        .read_to_end(&mut body)
        .map_err(|e| format!("{url}: {e}"))?;
    Ok(body)
}

/// The download address of the latest release asset matching `pattern`.
fn github_asset(repo: &str, pattern: &str) -> Result<(String, String), String> {
    let body = get(&format!(
        "https://api.github.com/repos/{repo}/releases/latest"
    ))?;
    let v: serde_json::Value = serde_json::from_slice(&body).map_err(|e| e.to_string())?;
    v["assets"]
        .as_array()
        .into_iter()
        .flatten()
        .find_map(|a| {
            let name = a["name"].as_str()?;
            glob(pattern, name).then(|| {
                Some((
                    name.to_string(),
                    a["browser_download_url"].as_str()?.to_string(),
                ))
            })?
        })
        .ok_or_else(|| format!("no {pattern} in the latest release of {repo}"))
}

/// Downloads and unpacks a server to `<install_dir>/<id>` and notes its
/// program there.
pub fn download(id: &str, d: &Download, install_dir: &Path, github: bool) -> Result<(), String> {
    let pattern = asset_for(d)
        .ok_or_else(|| format!("{id} has no download for this system ({})", platform()))?;
    let (name, url) = if github {
        github_asset(d.repo, pattern)?
    } else {
        let name = pattern.rsplit('/').next().unwrap_or(pattern).to_string();
        (name, pattern.to_string())
    };
    let bytes = get(&url)?;
    let dir = install_dir.join(id);
    // a fresh folder: an older version goes
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let bin = unpack(&name, &bytes, &dir, d.bin)?;
    let rel = bin.strip_prefix(&dir).unwrap_or(&bin);
    std::fs::write(dir.join(MARKER), rel.to_string_lossy().as_bytes())
        .map_err(|e| e.to_string())?;
    Ok(())
}

/// Unpacks `bytes` (named `name`) into `dir` and returns the program
/// named `bin` in it.
fn unpack(name: &str, bytes: &[u8], dir: &Path, bin: &str) -> Result<PathBuf, String> {
    let lower = name.to_ascii_lowercase();
    let exe = if cfg!(windows) { ".exe" } else { "" };
    let single = |data: Vec<u8>| -> Result<PathBuf, String> {
        let file = dir.join(format!("{}{exe}", bin.trim_end_matches('*')));
        std::fs::write(&file, data).map_err(|e| e.to_string())?;
        make_executable(&file);
        Ok(file)
    };
    if lower.ends_with(".zip") {
        let mut z = zip::ZipArchive::new(std::io::Cursor::new(bytes)).map_err(|e| e.to_string())?;
        z.extract(dir).map_err(|e| e.to_string())?;
    } else if lower.ends_with(".tar.gz") || lower.ends_with(".tgz") {
        let gz = flate2::read::GzDecoder::new(bytes);
        tar::Archive::new(gz)
            .unpack(dir)
            .map_err(|e| e.to_string())?;
    } else if lower.ends_with(".tar.xz") {
        let mut out = Vec::new();
        lzma_rs::xz_decompress(&mut std::io::BufReader::new(bytes), &mut out)
            .map_err(|e| format!("{name}: {e:?}"))?;
        tar::Archive::new(&out[..])
            .unpack(dir)
            .map_err(|e| e.to_string())?;
    } else if lower.ends_with(".gz") {
        let mut out = Vec::new();
        flate2::read::GzDecoder::new(bytes)
            .read_to_end(&mut out)
            .map_err(|e| e.to_string())?;
        return single(out);
    } else {
        // the program itself
        return single(bytes.to_vec());
    }
    let found = find_program(dir, bin, 6).ok_or_else(|| format!("{name} holds no {bin}"))?;
    make_executable(&found);
    Ok(found)
}

/// The file named `bin` (`*` at the end matches the rest; `.exe`, `.cmd`
/// and `.bat` are allowed on Windows) under `dir`, a `bin` folder's first.
fn find_program(dir: &Path, bin: &str, depth: usize) -> Option<PathBuf> {
    let matches = |p: &Path| -> bool {
        let Some(n) = p.file_name().and_then(|n| n.to_str()) else {
            return false;
        };
        let stem = if cfg!(windows) {
            ["exe", "cmd", "bat"]
                .iter()
                .find_map(|e| n.strip_suffix(&format!(".{e}")))
                .unwrap_or(if p.extension().is_some() { "" } else { n })
        } else {
            n
        };
        p.is_file() && glob(bin, stem)
    };
    let mut entries: Vec<PathBuf> = std::fs::read_dir(dir)
        .ok()?
        .flatten()
        .map(|e| e.path())
        .collect();
    entries.sort();
    if let Some(f) = entries.iter().find(|p| matches(p)) {
        return Some(f.clone());
    }
    if depth == 0 {
        return None;
    }
    entries.sort_by_key(|p| p.file_name().is_none_or(|n| n != "bin"));
    entries
        .iter()
        .filter(|p| p.is_dir())
        .find_map(|d| find_program(d, bin, depth - 1))
}

fn make_executable(path: &Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if let Ok(m) = std::fs::metadata(path) {
            let mut p = m.permissions();
            p.set_mode(p.mode() | 0o755);
            let _ = std::fs::set_permissions(path, p);
        }
    }
    let _ = path;
}

/// `PATH` with `dir` first.
pub fn path_with(dir: &Path) -> std::ffi::OsString {
    let old = std::env::var_os("PATH").unwrap_or_default();
    std::env::join_paths(std::iter::once(dir.to_path_buf()).chain(std::env::split_paths(&old)))
        .unwrap_or(old)
}

/// The folder holding NotepadEX's own `node`, when it downloaded one.
pub fn private_node_dir(install_dir: &Path) -> Option<PathBuf> {
    let rel = std::fs::read_to_string(install_dir.join("node").join(MARKER)).ok()?;
    let node = install_dir.join("node").join(rel.trim());
    node.is_file()
        .then(|| node.parent().expect("dir").to_path_buf())
}

pub fn npm_cli(install_dir: &Path) -> Option<PathBuf> {
    let dir = private_node_dir(install_dir)?;
    // <root>/bin/node with <root>/lib/node_modules, or <root>/node.exe with
    // <root>/node_modules on Windows
    [
        dir.join("../lib/node_modules/npm/bin/npm-cli.js"),
        dir.join("node_modules/npm/bin/npm-cli.js"),
    ]
    .into_iter()
    .find(|p| p.is_file())
}

/// NotepadEX's own Node.js (the current LTS from nodejs.org), downloaded
/// the first time an npm server is installed without npm on the machine.
pub fn ensure_node(install_dir: &Path) -> Result<PathBuf, String> {
    if let Some(dir) = private_node_dir(install_dir) {
        return Ok(dir.join(if cfg!(windows) { "node.exe" } else { "node" }));
    }
    let index = get("https://nodejs.org/dist/index.json")?;
    let v: serde_json::Value = serde_json::from_slice(&index).map_err(|e| e.to_string())?;
    let version = v
        .as_array()
        .into_iter()
        .flatten()
        .find(|r| r["lts"].is_string())
        .and_then(|r| r["version"].as_str())
        .ok_or("no Node.js LTS release found")?
        .to_string();
    let (os, ext) = match std::env::consts::OS {
        "windows" => ("win", "zip"),
        "macos" => ("darwin", "tar.gz"),
        _ => ("linux", "tar.gz"),
    };
    let arch = match std::env::consts::ARCH {
        "aarch64" => "arm64",
        _ => "x64",
    };
    let name = format!("node-{version}-{os}-{arch}.{ext}");
    let bytes = get(&format!("https://nodejs.org/dist/{version}/{name}"))?;
    let dir = install_dir.join("node");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let node = unpack(&name, &bytes, &dir, "node")?;
    let rel = node.strip_prefix(&dir).unwrap_or(&node);
    std::fs::write(dir.join(MARKER), rel.to_string_lossy().as_bytes())
        .map_err(|e| e.to_string())?;
    Ok(node)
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
    fn globs() {
        assert!(glob("clangd-linux-*.zip", "clangd-linux-19.1.2.zip"));
        assert!(!glob(
            "clangd-linux-*.zip",
            "clangd_indexing_tools-linux-19.1.2.zip"
        ));
        assert!(glob(
            "gleam-v*-x86_64-apple-darwin.tar.gz",
            "gleam-v1.9.0-x86_64-apple-darwin.tar.gz"
        ));
        assert!(!glob(
            "gleam-v*-x86_64-apple-darwin.tar.gz",
            "gleam-v1.9.0-x86_64-apple-darwin.tar.gz.sha256"
        ));
        assert!(glob("a*b*c", "aXbYc") && !glob("a*b*c", "aXc"));
        assert!(glob("exact", "exact") && !glob("exact", "exactly"));
    }

    #[test]
    fn every_download_covers_this_kind_of_machine() {
        for s in crate::servers::SERVERS {
            if let Install::GitHub(d) | Install::Url(d) = s.install {
                for (plat, _) in d.assets {
                    assert!(
                        [
                            "linux-x64",
                            "linux-arm64",
                            "macos-x64",
                            "macos-arm64",
                            "windows-x64",
                            "windows-arm64",
                            "any"
                        ]
                        .contains(plat),
                        "{}: {plat}",
                        s.id
                    );
                }
                assert!(!d.bin.is_empty());
            }
        }
    }

    #[test]
    fn unpacks_archives_and_single_programs() {
        let dir = std::env::temp_dir().join(format!("nex-lsp-unpack-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        // a .gz of the program itself
        let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        std::io::Write::write_all(&mut gz, b"#!/bin/sh\n").unwrap();
        let p = unpack("x-linux.gz", &gz.finish().unwrap(), &dir, "x").unwrap();
        assert!(p.ends_with(if cfg!(windows) { "x.exe" } else { "x" }));
        // a zip with the program in a bin folder
        let mut buf = std::io::Cursor::new(Vec::new());
        {
            let mut z = zip::ZipWriter::new(&mut buf);
            let o = zip::write::SimpleFileOptions::default();
            z.start_file("pkg/README", o).unwrap();
            z.start_file(
                if cfg!(windows) {
                    "pkg/bin/tool.exe"
                } else {
                    "pkg/bin/tool"
                },
                o,
            )
            .unwrap();
            std::io::Write::write_all(&mut z, b"bin").unwrap();
            z.finish().unwrap();
        }
        let p = unpack("tool.zip", buf.get_ref(), &dir, "tool").unwrap();
        assert!(p.parent().unwrap().ends_with("pkg/bin"));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn windows_lookup_skips_shell_scripts() {
        let pathext = ".COM;.EXE;.BAT;.CMD;.VBS;.JS;.WSH;.MSC";
        let names = windows_names("npm", pathext);
        // never the bare `npm` shell script Node.js ships beside npm.cmd
        assert!(!names.contains(&"npm".to_string()));
        assert!(names.contains(&"npm.cmd".to_string()));
        assert!(names.contains(&"npm.exe".to_string()));
        assert!(!names.contains(&"npm.js".to_string()));
        assert_eq!(windows_names("node.EXE", pathext), vec!["node.EXE"]);
        assert_eq!(windows_names("npm.cmd", pathext), vec!["npm.cmd"]);
        // a dot that is no extension of PATHEXT
        assert!(windows_names("lua-5.4", pathext).contains(&"lua-5.4.exe".to_string()));
        // no PATHEXT at all
        assert_eq!(
            windows_names("x", ""),
            vec!["x.com", "x.exe", "x.bat", "x.cmd"]
        );
    }

    #[test]
    fn npm_cmd_runs_through_its_node() {
        let dir = std::env::temp_dir().join(format!("nex-npm-beside-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let cli = dir.join("node_modules").join("npm").join("bin");
        std::fs::create_dir_all(&cli).unwrap();
        std::fs::write(dir.join("npm.cmd"), "").unwrap();
        std::fs::write(dir.join("npm"), "").unwrap();
        assert!(npm_beside(&dir.join("npm.cmd")).is_none());
        std::fs::write(dir.join("node.exe"), "").unwrap();
        assert!(npm_beside(&dir.join("npm.cmd")).is_none());
        std::fs::write(cli.join("npm-cli.js"), "").unwrap();
        let (node, js) = npm_beside(&dir.join("npm.cmd")).unwrap();
        assert_eq!(node, dir.join("node.exe"));
        assert_eq!(js, cli.join("npm-cli.js"));
        assert!(npm_beside(&dir.join("npm")).is_none());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// The layout npm leaves in `node_modules\.bin`: a shell script and a
    /// `.cmd` of the same name. Only the second one starts on Windows.
    #[cfg(windows)]
    #[test]
    fn starts_the_cmd_beside_a_shell_script() {
        let dir = std::env::temp_dir().join(format!("nex npm shim {}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let bin = dir.join("srv").join("node_modules").join(".bin");
        std::fs::create_dir_all(&bin).unwrap();
        std::fs::write(bin.join("nex-test-shim"), "#!/bin/sh\necho sh\n").unwrap();
        std::fs::write(bin.join("nex-test-shim.cmd"), "@echo cmd %1\r\n").unwrap();
        let script = Command::new(bin.join("nex-test-shim")).output();
        assert_eq!(script.unwrap_err().raw_os_error(), Some(193));
        let found = which("nex-test-shim", Some(&dir), "srv").unwrap();
        assert_eq!(found, bin.join("nex-test-shim.cmd"));
        let out = Command::new(&found).arg("--stdio").output().unwrap();
        assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "cmd --stdio");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// The npm of a machine that has one answers, started as `install` does.
    #[cfg(windows)]
    #[test]
    fn starts_the_installed_npm() {
        let Some(npm) = which("npm", None, "x") else {
            return;
        };
        let mut cmd = match npm_beside(&npm) {
            Some((node, cli)) => {
                let mut c = Command::new(node);
                c.arg(cli);
                c
            }
            None => Command::new(&npm),
        };
        let out = cmd.arg("--version").output().unwrap();
        assert!(out.status.success(), "{npm:?}: {out:?}");
    }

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
        assert!(install_command(
            crate::servers::by_id("haskell-language-server").unwrap(),
            dir
        )
        .is_none());
        assert!(which("definitely-not-a-program-xyz", None, "x").is_none());
    }
}
