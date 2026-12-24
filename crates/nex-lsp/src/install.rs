//! Finding server programs, and installing them the way zedex does:
//! release downloads from GitHub (rust-analyzer, clangd, LuaLS...), npm
//! packages with NotepadEX's own Node.js when none is installed, or the
//! user's go, cargo, dotnet, pip or gem.

use crate::servers::{Download, Install, ServerSpec};
use std::collections::BTreeMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Mutex;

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
        dirs.push(d.join(id).join("result").join("bin"));
        // the scripts of a Python environment made for the server
        dirs.push(
            d.join(id)
                .join("venv")
                .join(if cfg!(windows) { "Scripts" } else { "bin" }),
        );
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
    which_all(name, install_dir, id).into_iter().next()
}

/// Every program [`which`] could mean, best first. The first one is not
/// always a working one: rustup puts a `rust-analyzer` on `PATH` that only
/// reports an error until the component is installed.
pub fn which_all(name: &str, install_dir: Option<&Path>, id: &str) -> Vec<PathBuf> {
    let p = Path::new(name);
    if p.is_absolute() {
        return p.is_file().then(|| p.to_path_buf()).into_iter().collect();
    }
    let mut found = find_on_path(name, install_dir, id);
    found.extend(install_dir.and_then(|d| downloaded(d, id)));
    found
}

/// The program a download left in the folder of server `id`.
pub fn downloaded(install_dir: &Path, id: &str) -> Option<PathBuf> {
    let dir = install_dir.join(id);
    let rel = std::fs::read_to_string(dir.join(MARKER)).ok()?;
    let program = dir.join(rel.trim());
    program.is_file().then_some(program)
}

/// The program `name` in the folders of `path`, a `PATH`.
pub fn which_in(name: &str, path: &std::ffi::OsStr) -> Option<PathBuf> {
    programs(name, std::env::split_paths(path))
        .into_iter()
        .next()
}

fn find_on_path(name: &str, install_dir: Option<&Path>, id: &str) -> Vec<PathBuf> {
    let path = std::env::var_os("PATH").unwrap_or_default();
    let dirs = std::env::split_paths(&path).chain(extra_dirs(install_dir, id));
    programs(name, dirs)
}

fn programs(name: &str, dirs: impl Iterator<Item = PathBuf>) -> Vec<PathBuf> {
    let names = if cfg!(windows) {
        let pathext = std::env::var("PATHEXT").unwrap_or_default();
        windows_names(name, &pathext)
    } else {
        vec![name.to_string()]
    };
    let mut found: Vec<PathBuf> = Vec::new();
    for dir in dirs {
        for file in names.iter().map(|n| dir.join(n)) {
            if !found.contains(&file) && is_program(&file) {
                found.push(file);
            }
        }
    }
    found
}

fn is_program(path: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::metadata(path).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
    }
    #[cfg(not(unix))]
    path.is_file()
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

/// The command line that installs `spec`, if one can. Everything goes to
/// `<install_dir>/<id>`: nothing is added to the user's own packages, and
/// the program is found there whatever `PATH` says. A pip server gets a
/// Python environment first ([`install`] makes it), because the Pythons of
/// Linux distributions and Homebrew refuse `pip install` outside of one.
pub fn install_command(spec: &ServerSpec, install_dir: &Path) -> Option<(String, Vec<String>)> {
    let s = |x: &str| x.to_string();
    let own = install_dir.join(spec.id);
    let prefix = own.to_string_lossy().into_owned();
    let bin = own.join("bin").to_string_lossy().into_owned();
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
        // GOBIN says where to (see `install`)
        Install::Go(module) => (s("go"), vec![s("install"), format!("{module}@latest")]),
        Install::Cargo(krate) => (
            s("cargo"),
            vec![s("install"), s("--locked"), s("--root"), prefix, s(krate)],
        ),
        // `update` also installs, and does not fail on a second run
        Install::Dotnet(tool) => (
            s("dotnet"),
            vec![s("tool"), s("update"), s("--tool-path"), bin, s(tool)],
        ),
        Install::Pip(packages) => {
            let mut args = vec![s("-m"), s("pip"), s("install"), s("--upgrade")];
            args.extend(packages.iter().map(|p| s(p)));
            (venv_python(&own).to_string_lossy().into_owned(), args)
        }
        Install::Gem(gem) => (
            s("gem"),
            vec![
                s("install"),
                s("--no-document"),
                s("--install-dir"),
                prefix,
                s("--bindir"),
                bin,
                s(gem),
            ],
        ),
        Install::Nix(package) => (
            s("nix"),
            vec![
                s("--extra-experimental-features"),
                s("nix-command flakes"),
                s("build"),
                s(package),
                s("--out-link"),
                own.join("result").to_string_lossy().into_owned(),
            ],
        ),
        Install::Manual | Install::BuiltIn | Install::GitHub(_) | Install::Url(_) => return None,
    })
}

/// The interpreter of the Python environment in server folder `own`.
fn venv_python(own: &Path) -> PathBuf {
    own.join("venv").join(if cfg!(windows) {
        "Scripts/python.exe"
    } else {
        "bin/python"
    })
}

/// Environment variables a server installed in `own` needs to run.
pub fn run_env(install: Install, own: &Path) -> Vec<(String, String)> {
    match install {
        // its start script looks for Java there first
        Install::GitHub(d) | Install::Url(d) if d.java.is_some() => d
            .java
            .and_then(|versions| find_java(own.parent(), versions))
            .and_then(|java| {
                // /usr/bin/java is a link to the one in its home
                let real = java.canonicalize().ok()?;
                let home = real.parent()?.parent()?.to_string_lossy().into_owned();
                // Windows' long form of a path confuses batch files
                let home = home.trim_start_matches(r"\\?\").to_string();
                Some(vec![("JAVA_HOME".into(), home)])
            })
            .unwrap_or_default(),
        // programs that came with the server (elm-language-server runs the
        // Elm compiler), after the user's own
        Install::Npm(_) => {
            let bin = own.join("node_modules").join(".bin");
            let path = std::env::var_os("PATH").unwrap_or_default();
            let dirs = std::env::split_paths(&path).chain([bin]);
            std::env::join_paths(dirs)
                .map(|p| vec![("PATH".into(), p.to_string_lossy().into_owned())])
                .unwrap_or_default()
        }
        Install::Gem(_) => vec![("GEM_HOME".into(), own.to_string_lossy().into_owned())],
        // a tool's program looks for .NET only where its installer puts it
        Install::Dotnet(_) if std::env::var_os("DOTNET_ROOT").is_none() => {
            which("dotnet", None, "")
                .and_then(|p| p.canonicalize().ok())
                .and_then(|p| Some(p.parent()?.to_path_buf()))
                .filter(|dir| dir.join("host").is_dir())
                .map(|dir| {
                    let dir = dir.to_string_lossy();
                    vec![(
                        "DOTNET_ROOT".into(),
                        dir.trim_start_matches(r"\\?\").to_string(),
                    )]
                })
                .unwrap_or_default()
        }
        _ => Vec::new(),
    }
}

/// Runs `cmd`; the error is the end of what it printed.
fn run(cmd: &mut Command) -> Result<String, String> {
    hide_console(cmd);
    let out = cmd
        .stdin(std::process::Stdio::null())
        .output()
        .map_err(|e| format!("{}: {e}", cmd.get_program().to_string_lossy()))?;
    if out.status.success() {
        return Ok(String::from_utf8_lossy(&out.stdout).into_owned());
    }
    // some tools (dotnet) print their errors to stdout
    let mut text = String::from_utf8_lossy(&out.stderr).into_owned();
    if text.trim().is_empty() {
        text = String::from_utf8_lossy(&out.stdout).into_owned();
    }
    let tail: Vec<&str> = text.lines().rev().take(6).collect();
    Err(tail.into_iter().rev().collect::<Vec<_>>().join("\n"))
}

/// A Python 3 that runs. On Windows `python` may be the stub that opens
/// the Microsoft Store, so each candidate is tried.
fn python() -> Option<PathBuf> {
    let names: &[&str] = if cfg!(windows) {
        &["python", "py", "python3"]
    } else {
        &["python3", "python"]
    };
    names.iter().flat_map(|n| which_all(n, None, "")).find(|p| {
        run(Command::new(p).args(["-c", "import sys; print(sys.version_info[0])"]))
            .is_ok_and(|v| v.trim() == "3")
    })
}

/// The oldest Node.js current servers run with: yaml-language-server,
/// typescript-language-server and others ask for 22.
const NODE_MIN: (u32, u32) = (22, 22);

/// "v22.13.1" as (22, 13).
fn version_pair(text: &str) -> Option<(u32, u32)> {
    let mut parts = text.trim().trim_start_matches('v').split('.');
    Some((parts.next()?.parse().ok()?, parts.next()?.parse().ok()?))
}

/// The machine's npm, when the Node.js that runs it is recent enough.
fn system_npm() -> Option<PathBuf> {
    let npm = which("npm", None, "")?;
    let node = which("node", None, "")?;
    let version = run(Command::new(node).arg("--version")).ok()?;
    (version_pair(&version)? >= NODE_MIN).then_some(npm)
}

/// Runs the installer of `spec` (blocking); the error carries the tool's
/// output.
pub fn install(spec: &ServerSpec, install_dir: &Path) -> Result<(), String> {
    match spec.install {
        Install::GitHub(d) | Install::Url(d) => {
            if let Some(versions) = d.java {
                java(install_dir, versions)?;
            }
            if let Some(missing) = missing_runtime(d) {
                return Err(format!("{missing} is not installed."));
            }
            let github = matches!(spec.install, Install::GitHub(_));
            return download(spec.id, d, install_dir, github);
        }
        _ => {}
    }
    let own = install_dir.join(spec.id);
    std::fs::create_dir_all(&own).map_err(|e| e.to_string())?;
    if let Install::Pip(_) = spec.install {
        let python = python().ok_or_else(|| format!("Python 3 is not installed. {}", spec.hint))?;
        // --clear: an environment of a Python since removed does not work
        run(Command::new(python)
            .args(["-m", "venv", "--clear"])
            .arg(own.join("venv")))
        .map_err(|e| format!("cannot make a Python environment: {e}"))?;
    }
    let (program, args) =
        install_command(spec, install_dir).ok_or_else(|| spec.hint.to_string())?;
    let mut path_env = None;
    // node and npm's own script, when npm runs through node
    let mut script = None;
    let exe = if program == "npm" {
        match system_npm() {
            Some(npm) => match npm_beside(&npm) {
                Some((node, cli)) => {
                    path_env = Some(path_with(node.parent().expect("bin dir")));
                    script = Some(cli);
                    node
                }
                None => npm,
            },
            // no npm, or one too old for the servers: NotepadEX's own
            // Node.js, as zedex brings its own
            None => {
                let node = ensure_node(install_dir)?;
                path_env = Some(path_with(node.parent().expect("bin dir")));
                script = Some(npm_cli(install_dir).ok_or("npm is missing from Node.js")?);
                node
            }
        }
    } else {
        which(&program, None, spec.id)
            .ok_or_else(|| format!("`{program}` is not installed. {}", spec.hint))?
    };
    let mut cmd = Command::new(&exe);
    if let Some(script) = script {
        cmd.arg(script);
    }
    cmd.args(&args).current_dir(&own);
    if let Install::Go(_) = spec.install {
        cmd.env("GOBIN", own.join("bin"));
    }
    if let Some(p) = path_env {
        cmd.env("PATH", p);
    }
    run(&mut cmd).map(|_| ())
}

/// What a download needs to run that NotepadEX does not bring.
fn missing_runtime(d: &Download) -> Option<&'static str> {
    (d.bin.ends_with(".ps1") && powershell().is_none()).then_some("PowerShell")
}

fn powershell() -> Option<PathBuf> {
    which("pwsh", None, "").or_else(|| which("powershell", None, ""))
}

/// Whether what `spec`'s installer runs is on this machine; NotepadEX
/// brings Node.js and Java itself.
pub fn can_install(spec: &ServerSpec) -> bool {
    match spec.install {
        Install::Npm(_) => true,
        Install::GitHub(d) | Install::Url(d) => {
            asset_for(d).is_some() && missing_runtime(d).is_none()
        }
        Install::Go(_) => which("go", None, "").is_some(),
        Install::Cargo(_) => which("cargo", None, "").is_some(),
        Install::Dotnet(_) => which("dotnet", None, "").is_some(),
        Install::Pip(_) => python().is_some(),
        Install::Gem(_) => which("gem", None, "").is_some(),
        Install::Nix(_) => which("nix", None, "").is_some(),
        Install::Manual | Install::BuiltIn => false,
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
    asset_on(d, platform())
}

/// The asset of `d` for a platform named as [`platform`] does.
fn asset_on(d: &Download, p: &str) -> Option<&'static str> {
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

pub(crate) fn get(url: &str) -> Result<Vec<u8>, String> {
    let mut request = agent().get(url);
    // CI runs share their address with many others: a token has its own limit
    if url.starts_with("https://api.github.com/") {
        if let Some(t) = std::env::var("GITHUB_TOKEN").ok().filter(|t| !t.is_empty()) {
            request = request.set("Authorization", &format!("Bearer {t}"));
        }
    }
    let resp = request.call().map_err(|e| format!("{url}: {e}"))?;
    let mut body = Vec::new();
    resp.into_reader()
        .take(1 << 30)
        .read_to_end(&mut body)
        .map_err(|e| format!("{url}: {e}"))?;
    Ok(body)
}

/// [`get`] for a large file: `progress` hears of the bytes so far and of
/// all of them (0: not known).
pub(crate) fn get_with(url: &str, progress: impl Fn(u64, u64)) -> Result<Vec<u8>, String> {
    let resp = agent().get(url).call().map_err(|e| format!("{url}: {e}"))?;
    let all: u64 = resp
        .header("Content-Length")
        .and_then(|n| n.parse().ok())
        .unwrap_or(0);
    let mut from = resp.into_reader().take(1 << 30);
    let mut body = Vec::new();
    loop {
        let n = (&mut from)
            .take(1 << 20)
            .read_to_end(&mut body)
            .map_err(|e| format!("{url}: {e}"))?;
        progress(body.len() as u64, all);
        if n == 0 {
            return Ok(body);
        }
    }
}

/// The first asset of a release (GitHub's JSON) matching `pattern`.
fn asset_in(release: &serde_json::Value, pattern: &str) -> Option<(String, String)> {
    release["assets"].as_array()?.iter().find_map(|a| {
        let name = a["name"].as_str()?;
        let url = a["browser_download_url"].as_str()?;
        glob(pattern, name).then(|| (name.to_string(), url.to_string()))
    })
}

/// The asset matching `pattern` in the page GitHub shows of a release's
/// assets (links to `/owner/name/releases/download/<tag>/<asset>`).
fn asset_in_page(html: &str, pattern: &str) -> Option<(String, String)> {
    html.split("href=\"").skip(1).find_map(|rest| {
        let href = rest.split('"').next()?;
        let name = href.rsplit('/').next()?;
        (href.contains("/releases/download/") && glob(pattern, name))
            .then(|| (name.to_string(), format!("https://github.com{href}")))
    })
}

/// The name and download address of the newest release asset of `repo`
/// matching `pattern`.
pub fn github_asset(repo: &str, pattern: &str) -> Result<(String, String), String> {
    // a fixed name needs no lookup
    if !pattern.contains('*') {
        let url = format!("https://github.com/{repo}/releases/latest/download/{pattern}");
        if agent().head(&url).call().is_ok() {
            return Ok((pattern.to_string(), url));
        }
    }
    // The API lists the releases, but only answers 60 times an hour per
    // address without an account; the web page has no such limit.
    let api = format!("https://api.github.com/repos/{repo}/releases");
    let lookup = |url: &str| -> Result<serde_json::Value, String> {
        serde_json::from_slice(&get(url)?).map_err(|e| e.to_string())
    };
    let error = match lookup(&format!("{api}/latest")) {
        Ok(latest) => match asset_in(&latest, pattern) {
            Some(found) => return Ok(found),
            // the newest release may still be building, or be of another
            // part of the project
            None => match lookup(&format!("{api}?per_page=30")) {
                Ok(all) => {
                    let found = all
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter(|r| r["prerelease"].as_bool() != Some(true))
                        .find_map(|r| asset_in(r, pattern));
                    return found.ok_or_else(|| format!("no {pattern} in the releases of {repo}"));
                }
                Err(e) => e,
            },
        },
        Err(e) => e,
    };
    let page = || -> Option<(String, String)> {
        let latest = agent()
            .get(&format!("https://github.com/{repo}/releases/latest"))
            .call()
            .ok()?;
        let tag = latest.get_url().split("/releases/tag/").nth(1)?.to_string();
        let html = get(&format!(
            "https://github.com/{repo}/releases/expanded_assets/{tag}"
        ))
        .ok()?;
        asset_in_page(&String::from_utf8_lossy(&html), pattern)
    };
    page().ok_or(error)
}

/// Downloads and unpacks a server to `<install_dir>/<id>` and notes its
/// program there.
pub fn download(id: &str, d: &Download, install_dir: &Path, github: bool) -> Result<(), String> {
    download_for(platform(), id, d, install_dir, github)
}

/// [`download`] for another system than this one, named as [`platform`]
/// does: its programs are copied there.
pub fn download_for(
    platform: &str,
    id: &str,
    d: &Download,
    install_dir: &Path,
    github: bool,
) -> Result<(), String> {
    let windows = platform.starts_with("windows");
    let pattern = asset_on(d, platform)
        .ok_or_else(|| format!("{id} has no download for this system ({platform})"))?;
    let (name, url) = if github {
        github_asset(d.repo, pattern)?
    } else {
        // the address may hold the version of the latest GitHub release
        let url = if pattern.contains("${version}") {
            pattern.replace("${version}", &latest_version(d.repo)?)
        } else {
            pattern.to_string()
        };
        (url.rsplit('/').next().unwrap_or(&url).to_string(), url)
    };
    let bin = d
        .bin
        .replace("${script}", if windows { "bat" } else { "sh" });
    fetch(id, &name, &url, &bin, install_dir, windows).map(|_| ())
}

/// The version of the latest release of `repo` ("0.38.3" of tag v0.38.3).
fn latest_version(repo: &str) -> Result<String, String> {
    let url = format!("https://github.com/{repo}/releases/latest");
    let resp = agent()
        .get(&url)
        .call()
        .map_err(|e| format!("{url}: {e}"))?;
    resp.get_url()
        .split("/releases/tag/")
        .nth(1)
        .map(|t| t.trim_start_matches('v').to_string())
        .ok_or_else(|| format!("no release of {repo} found"))
}

/// Downloads `url` (a file `name`) to `<install_dir>/<id>` and notes the
/// program `bin` in it. It is unpacked beside the folder first, so a
/// download that fails half way leaves the older version alone.
fn fetch(
    id: &str,
    name: &str,
    url: &str,
    bin: &str,
    install_dir: &Path,
    windows: bool,
) -> Result<PathBuf, String> {
    let bytes = get(url)?;
    let dir = install_dir.join(id);
    let new = install_dir.join(format!("{id}.new"));
    let _ = std::fs::remove_dir_all(&new);
    std::fs::create_dir_all(&new).map_err(|e| e.to_string())?;
    let done = unpack(name, &bytes, &new, bin, windows).and_then(|program| {
        let rel = program.strip_prefix(&new).unwrap_or(&program).to_path_buf();
        std::fs::write(new.join(MARKER), rel.to_string_lossy().as_bytes())
            .map_err(|e| e.to_string())?;
        if dir.exists() {
            std::fs::remove_dir_all(&dir).map_err(|e| e.to_string())?;
        }
        rename(&new, &dir)?;
        Ok(dir.join(rel))
    });
    let _ = std::fs::remove_dir_all(&new);
    done
}

/// Gives the folder `new` its name `dir`. Windows refuses while a virus
/// scanner still reads the new files.
pub(crate) fn rename(new: &Path, dir: &Path) -> Result<(), String> {
    let mut tries = 0;
    while let Err(e) = std::fs::rename(new, dir) {
        tries += 1;
        if tries == 20 {
            return Err(format!("{}: {e}", dir.display()));
        }
        std::thread::sleep(std::time::Duration::from_millis(250));
    }
    Ok(())
}

/// Unpacks `bytes` (named `name`) into `dir` and returns the program
/// named `bin` in it; `windows`: it is for Windows.
pub(crate) fn unpack(
    name: &str,
    bytes: &[u8],
    dir: &Path,
    bin: &str,
    windows: bool,
) -> Result<PathBuf, String> {
    let lower = name.to_ascii_lowercase();
    let exe = if windows { ".exe" } else { "" };
    let single = |data: Vec<u8>| -> Result<PathBuf, String> {
        let file = dir.join(format!("{}{exe}", bin.trim_end_matches('*')));
        std::fs::write(&file, data).map_err(|e| e.to_string())?;
        make_executable(&file);
        Ok(file)
    };
    // a .vsix (CodeLLDB) is a zip
    if lower.ends_with(".zip") || lower.ends_with(".vsix") {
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
    let found =
        find_program(dir, bin, 6, windows).ok_or_else(|| format!("{name} holds no {bin}"))?;
    make_executable(&found);
    Ok(found)
}

/// The file named `bin` (`*` at the end matches the rest; `.exe`, `.cmd`
/// and `.bat` are allowed on Windows) under `dir`, a `bin` folder's first.
fn find_program(dir: &Path, bin: &str, depth: usize, windows: bool) -> Option<PathBuf> {
    let matches = |p: &Path| -> bool {
        let Some(n) = p.file_name().and_then(|n| n.to_str()) else {
            return false;
        };
        let stem = if windows {
            ["exe", "cmd", "bat"]
                .iter()
                .find_map(|e| n.strip_suffix(&format!(".{e}")))
                .unwrap_or(if p.extension().is_some() { "" } else { n })
        } else {
            n
        };
        // (a Windows program comes with a script for the other systems)
        if windows && stem == n && dir.join(format!("{n}.bat")).is_file() {
            return false;
        }
        // a program named with its extension (.jar, .ps1) matches as it is
        p.is_file() && (glob(bin, stem) || (bin.contains('.') && glob(bin, n)))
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
        .find_map(|d| find_program(d, bin, depth - 1, windows))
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
    path_with_in(dir, None)
}

/// `path` (or `PATH`) with `dir` first.
pub fn path_with_in(dir: &Path, path: Option<std::ffi::OsString>) -> std::ffi::OsString {
    let old = path.unwrap_or_else(|| std::env::var_os("PATH").unwrap_or_default());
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
    let url = format!("https://nodejs.org/dist/{version}/{name}");
    fetch("node", &name, &url, "node", install_dir, cfg!(windows))
}

/// The Java NotepadEX downloads (a long-term release).
const JAVA: u32 = 25;

/// "openjdk version \"21.0.4\" ..." as 21 (and "1.8.0" as 8).
fn java_major(text: &str) -> Option<u32> {
    let version = text.split('"').nth(1)?;
    let mut parts = version.split(['.', '-', '+']);
    match parts.next()?.parse().ok()? {
        1 => parts.next()?.parse().ok(),
        n => Some(n),
    }
}

/// The major version of the Java `program`, 0 if it does not run (asked
/// once).
fn java_version(program: &Path) -> u32 {
    static KNOWN: Mutex<BTreeMap<PathBuf, u32>> = Mutex::new(BTreeMap::new());
    let mut known = KNOWN.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(&version) = known.get(program) {
        return version;
    }
    let mut cmd = Command::new(program);
    hide_console(&mut cmd);
    // java -version prints to stderr
    let version = cmd
        .arg("-version")
        .output()
        .ok()
        .and_then(|o| java_major(&String::from_utf8_lossy(&o.stderr)))
        .unwrap_or(0);
    known.insert(program.to_path_buf(), version);
    version
}

/// A Java for the servers written in it: `JAVA_HOME`'s or the one on
/// `PATH` when it is of `versions` (the oldest and the newest), or the one
/// [`java`] downloaded.
pub fn find_java(install_dir: Option<&Path>, versions: (u32, u32)) -> Option<PathBuf> {
    let exe = if cfg!(windows) { "java.exe" } else { "java" };
    let home = std::env::var_os("JAVA_HOME").map(|h| PathBuf::from(h).join("bin").join(exe));
    home.into_iter()
        .chain(which("java", None, ""))
        .find(|p| p.is_file() && (versions.0..=versions.1).contains(&java_version(p)))
        .or_else(|| downloaded(install_dir?, &format!("java-{}", JAVA.min(versions.1))))
}

/// [`find_java`], downloading a Java runtime (Eclipse Temurin) when the
/// machine has none of `versions`.
pub fn java(install_dir: &Path, versions: (u32, u32)) -> Result<PathBuf, String> {
    if let Some(java) = find_java(Some(install_dir), versions) {
        return Ok(java);
    }
    let (os, ext) = match std::env::consts::OS {
        "windows" => ("windows", "zip"),
        "macos" => ("mac", "tar.gz"),
        _ => ("linux", "tar.gz"),
    };
    let arch = match std::env::consts::ARCH {
        "aarch64" => "aarch64",
        _ => "x64",
    };
    let version = JAVA.min(versions.1);
    let url = format!(
        "https://api.adoptium.net/v3/binary/latest/{version}/ga/{os}/{arch}/jre/hotspot/normal/eclipse"
    );
    let id = format!("java-{version}");
    fetch(
        &id,
        &format!("jre.{ext}"),
        &url,
        "java",
        install_dir,
        cfg!(windows),
    )
}

/// The program and first arguments that run `program` when it is not an
/// executable itself: a .jar needs Java, a .ps1 PowerShell, a .phar PHP.
/// `None` when that is not installed.
pub fn runner(program: PathBuf, install_dir: Option<&Path>) -> Option<(PathBuf, Vec<String>)> {
    let file = program.to_string_lossy().into_owned();
    let ext = program
        .extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    Some(match ext.as_str() {
        "jar" => (
            find_java(install_dir, (JAVA, u32::MAX))?,
            vec!["-jar".into(), file],
        ),
        "phar" => (which("php", None, "")?, vec![file]),
        "ps1" => (
            powershell()?,
            [
                "-NoLogo",
                "-NoProfile",
                "-NonInteractive",
                "-ExecutionPolicy",
                "Bypass",
                "-File",
                &file,
            ]
            .map(String::from)
            .to_vec(),
        ),
        _ => (program, Vec::new()),
    })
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
        let p = unpack(
            "x-linux.gz",
            &gz.finish().unwrap(),
            &dir,
            "x",
            cfg!(windows),
        )
        .unwrap();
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
        let p = unpack("tool.zip", buf.get_ref(), &dir, "tool", cfg!(windows)).unwrap();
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
    fn versions() {
        assert_eq!(version_pair("v22.13.1\n"), Some((22, 13)));
        assert_eq!(version_pair("nonsense"), None);
        assert_eq!(java_major("openjdk version \"21.0.4\" 2024"), Some(21));
        assert_eq!(java_major("java version \"1.8.0_401\""), Some(8));
        assert_eq!(java_major("openjdk version \"25-ea\""), Some(25));
    }

    #[test]
    fn finds_assets_without_the_api() {
        let html = r#"<a href="/o/r/releases/download/v1.2/tool-1.2-linux.zip.sha256" x>
            <a href="/o/r/releases/download/v1.2/tool-1.2-linux.zip" rel="nofollow">"#;
        assert_eq!(
            asset_in_page(html, "tool-*-linux.zip"),
            Some((
                "tool-1.2-linux.zip".to_string(),
                "https://github.com/o/r/releases/download/v1.2/tool-1.2-linux.zip".to_string()
            ))
        );
        assert_eq!(asset_in_page(html, "tool-*-mac.zip"), None);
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
        // nothing is installed into the user's own packages
        for id in ["asm-lsp", "csharp-ls", "ruby-lsp"] {
            let (_, a) = install_command(crate::servers::by_id(id).unwrap(), dir).unwrap();
            let own = dir.join(id).to_string_lossy().into_owned();
            assert!(a.iter().any(|x| x.starts_with(&own)), "{id}: {a:?}");
        }
        let (p, _) = install_command(crate::servers::by_id("fortls").unwrap(), dir).unwrap();
        assert!(Path::new(&p).starts_with(dir.join("fortls").join("venv")));
        assert!(install_command(crate::servers::by_id("clangd").unwrap(), dir).is_none());
        assert!(install_command(
            crate::servers::by_id("haskell-language-server").unwrap(),
            dir
        )
        .is_none());
        assert!(which("definitely-not-a-program-xyz", None, "x").is_none());
    }
}
