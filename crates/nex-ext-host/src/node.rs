//! Node.js and npm for extensions: the `node` on PATH, or the one NotepadEX
//! downloads for npm language servers (nex-lsp).

use std::path::{Path, PathBuf};
use std::process::Command;

pub fn node_binary(install_dir: &Path) -> Result<PathBuf, String> {
    if let Some(p) = nex_lsp::install::which("node", None, "") {
        return Ok(p);
    }
    nex_lsp::install::ensure_node(install_dir)
}

/// Nothing has to be downloaded for [`node_binary`] and [`npm_install`].
pub fn is_there(install_dir: &Path) -> bool {
    let which = |name| nex_lsp::install::which(name, None, "").is_some();
    (which("node") && which("npm")) || nex_lsp::install::npm_cli(install_dir).is_some()
}

/// `npm` and its arguments: the system npm, or `node npm-cli.js`.
fn npm(install_dir: &Path) -> Result<Command, String> {
    if nex_lsp::install::which("node", None, "").is_some() {
        if let Some(npm) = nex_lsp::install::which("npm", None, "") {
            return Ok(Command::new(npm));
        }
    }
    let node = nex_lsp::install::ensure_node(install_dir)?;
    let cli = nex_lsp::install::npm_cli(install_dir).ok_or("npm is missing from Node.js")?;
    let mut cmd = Command::new(&node);
    cmd.arg(cli);
    cmd.env(
        "PATH",
        nex_lsp::install::path_with(node.parent().expect("bin dir")),
    );
    Ok(cmd)
}

pub fn npm_latest_version(package: &str) -> Result<String, String> {
    let url = format!("https://registry.npmjs.org/{}", package.replace('/', "%2F"));
    let body = crate::http::get(&url, &[]).map_err(|e| format!("{e:#}"))?;
    let v: serde_json::Value = serde_json::from_slice(&body).map_err(|e| e.to_string())?;
    v["dist-tags"]["latest"]
        .as_str()
        .map(str::to_string)
        .ok_or_else(|| format!("no latest version of {package} on npm"))
}

pub fn npm_installed_version(dir: &Path, package: &str) -> Result<Option<String>, String> {
    let file = dir.join("node_modules").join(package).join("package.json");
    let text = match std::fs::read_to_string(&file) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.to_string()),
    };
    let v: serde_json::Value = serde_json::from_str(&text).map_err(|e| e.to_string())?;
    Ok(v["version"].as_str().map(str::to_string))
}

pub fn npm_install(
    install_dir: &Path,
    dir: &Path,
    package: &str,
    version: &str,
    platform: Option<&str>,
) -> Result<(), String> {
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let mut cmd = npm(install_dir)?;
    cmd.args([
        "install",
        "--no-fund",
        "--no-audit",
        "--no-save",
        "--prefix",
    ])
    .arg(dir)
    .arg(format!("{package}@{version}"))
    .current_dir(dir);
    // for another system: packages with programs in them have one of each
    if let Some((os, cpu)) = platform.and_then(|p| p.split_once('-')) {
        let os = if os == "macos" { "darwin" } else { os };
        cmd.arg(format!("--os={os}")).arg(format!("--cpu={cpu}"));
    }
    crate::hide_console(&mut cmd);
    let out = cmd.output().map_err(|e| e.to_string())?;
    if out.status.success() {
        Ok(())
    } else {
        Err(format!(
            "npm install {package}@{version} failed: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        ))
    }
}
