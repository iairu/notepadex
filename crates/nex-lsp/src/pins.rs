//! The version and the checksums of every tool NotepadEX installs
//! (`pins.json`, which `examples/pins.rs` writes). A tool is installed in
//! the version that is there or not at all: a new one comes with a new
//! NotepadEX, after it was checked, and a file that was changed on its way
//! or at its source is not run.

use serde_json::{json, Value};
use sha2::{Digest, Sha256, Sha512};
use std::sync::OnceLock;

fn all() -> &'static Value {
    static PINS: OnceLock<Value> = OnceLock::new();
    PINS.get_or_init(|| serde_json::from_str(include_str!("../pins.json")).unwrap_or_default())
}

pub fn version(id: &str) -> Option<&'static str> {
    all()[id]["version"].as_str()
}

/// A file to download, and the SHA-256 it must have.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct File {
    pub url: &'static str,
    pub sha256: &'static str,
}

/// The download of `id` for a platform named as
/// [`crate::install::platform`] does.
pub fn file(id: &str, platform: &str) -> Option<File> {
    let files = &all()[id]["files"];
    let f = files.get(platform).or_else(|| files.get("any"))?;
    Some(File {
        url: f["url"].as_str()?,
        sha256: f["sha256"].as_str()?,
    })
}

/// The `package.json` and `package-lock.json` of an npm tool: `npm ci`
/// installs what the second one says, and checks it.
pub fn npm(id: &str) -> Option<(String, String)> {
    let packages = all()[id].get("packages")?;
    let project = json!({"private": true, "dependencies": packages[""]["dependencies"]});
    let lock = json!({"lockfileVersion": 3, "requires": true, "packages": packages});
    Some((project.to_string(), lock.to_string()))
}

fn lines(id: &str, key: &str) -> Option<Vec<&'static str>> {
    all()[id][key]
        .as_array()?
        .iter()
        .map(Value::as_str)
        .collect()
}

/// The requirements file of a pip tool, a checksum with each package.
pub fn requirements(id: &str) -> Option<String> {
    Some(lines(id, "requirements")?.join("\n") + "\n")
}

/// A gem and all it needs, as `name:version`.
pub fn gems(id: &str) -> Option<Vec<&'static str>> {
    lines(id, "gems")
}

fn differs(name: &str) -> String {
    format!(
        "{name} is not the file NotepadEX expects (its checksum differs), so it was not installed. \
         It may have been changed on its way or at its source."
    )
}

/// Whether `bytes`, the file `name`, are what was pinned.
pub fn check(name: &str, bytes: &[u8], sha256: &str) -> Result<(), String> {
    let hash: String = Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    if hash.eq_ignore_ascii_case(sha256) {
        Ok(())
    } else {
        Err(differs(name))
    }
}

/// [`check`] with npm's `integrity` ("sha512-..." in Base64).
pub fn check_integrity(name: &str, bytes: &[u8], integrity: &str) -> Result<(), String> {
    use base64::Engine as _;
    let hash = base64::engine::general_purpose::STANDARD.encode(Sha512::digest(bytes));
    if integrity
        .split_whitespace()
        .any(|i| i.strip_prefix("sha512-") == Some(&hash))
    {
        Ok(())
    } else {
        Err(differs(name))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::servers::{Install, DEBUGGERS, PRETTIER, SERVERS};

    #[test]
    fn every_tool_is_pinned() {
        let platforms = |id: &str, d: &crate::servers::Download| {
            for (platform, _) in d.assets {
                let f = file(id, platform).unwrap_or_else(|| panic!("{id}: {platform}"));
                assert!(f.url.starts_with("https://"), "{id}");
                assert_eq!(f.sha256.len(), 64, "{id}");
                assert!(!f.url.contains("latest"), "{id}: {}", f.url);
            }
        };
        for s in SERVERS.iter().chain([&PRETTIER]) {
            match s.install {
                Install::Manual | Install::BuiltIn => continue,
                Install::GitHub(d) | Install::Url(d) => platforms(s.id, d),
                Install::Npm(_) => {
                    let packages = all()[s.id]["packages"].as_object().expect(s.id);
                    for (at, p) in packages.iter().filter(|(at, _)| !at.is_empty()) {
                        let from = p["resolved"].as_str().unwrap_or_default();
                        let commit = from.starts_with("git+") && from.contains('#');
                        assert!(
                            p["integrity"].is_string() || p["inBundle"] == true || commit,
                            "{}: {at}",
                            s.id
                        );
                    }
                }
                Install::Pip(_) => assert!(requirements(s.id).unwrap().contains("--hash=sha256:")),
                Install::Gem(_) => assert!(gems(s.id).unwrap().iter().all(|g| g.contains(':'))),
                Install::Go(_) | Install::Cargo(_) | Install::Dotnet(_) | Install::Nix(_) => {}
            }
            assert!(version(s.id).is_some(), "{}", s.id);
        }
        for (id, d) in DEBUGGERS {
            platforms(id, d);
        }
        for (platform, _) in crate::install::NODE_FILES {
            assert!(file(crate::install::NODE, platform).is_some());
        }
    }

    #[test]
    fn a_changed_file_is_refused() {
        let sum = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
        assert!(check("x.zip", b"abc", sum).is_ok());
        assert!(check("x.zip", b"abd", sum).unwrap_err().contains("x.zip"));
        assert!(check_integrity("x.tgz", b"abc", "sha512-AAAA").is_err());
        assert!(check_integrity("x.tgz", b"abc", "").is_err());
    }
}
