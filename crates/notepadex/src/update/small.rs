//! Small updates: only what changed is downloaded, as a patch, and the
//! package is made from it and the installed program (crates/nex-patch).
//!
//! A release has a list of its patches for each system, with a signature as
//! each package has one ([`super::signature`]). The list has the SHA-256 of the
//! patches and of the packages that they make, and both are checked: what is
//! installed in the end is as surely NotepadEX's as a whole package is.
//!
//! There is none for a version that is too old, for a program that somebody
//! changed, and for the AppImage. Then, and whenever anything goes wrong here,
//! the whole package is downloaded instead.

use super::desktop::{Package, Release};
use super::install::Kind;
use super::signature;
use nex_patch::{Entry, List, Patch, Sum};
use serde::{Deserialize, Serialize};
use sha2::Digest as _;
use std::path::{Path, PathBuf};

/// A list of patches has about 1 KB for each.
pub const LONGEST_LIST: u64 = 64 << 10;

/// The patch for the installed version.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Small {
    pub url: String,
    /// Of the patch.
    pub size: u64,
    pub sha256: String,
    /// The SHA-256 of the package that it makes. That is another one than
    /// that of the release: it is not compressed.
    pub makes: String,
}

/// The list of patches for a copy that was installed as `kind`.
pub fn list_name(kind: Kind, version: &str) -> Option<String> {
    let system = match kind {
        Kind::Msi | Kind::WindowsZip => "windows-x64",
        Kind::MacApp => "macos-universal",
        Kind::LinuxTar | Kind::Deb => "linux-x64",
        // it is the package itself, and stays compressed
        Kind::AppImage => return None,
    };
    Some(format!("NotepadEX-{version}-{system}.patches.json"))
}

/// Where the installed file is that a patch calls `name`: seen from the
/// folder of the program, which can have been renamed.
fn installed(exe: &Path, name: &str) -> PathBuf {
    if matches!(name, "notepadex" | "notepadex.exe") {
        return exe.to_path_buf();
    }
    exe.with_file_name(name)
}

/// Whether the patch is for the program at `exe`.
fn fits(entry: &Entry, exe: &Path) -> bool {
    let size = |f: &Path| f.metadata().map(|m| m.len()).ok();
    let files = || entry.installed.iter().map(|f| (installed(exe, &f.name), f));
    // the sizes first: only one of the versions is read as a whole then
    !entry.installed.is_empty()
        && files().all(|(path, f)| size(&path) == Some(f.sum.size))
        && files().all(|(path, f)| Sum::of_file(&path).is_ok_and(|s| s == f.sum))
}

/// The patch in `release` that makes the package for the program at `exe`,
/// if there is one with a good signature. `get` downloads a text.
pub fn find(
    release: &Release,
    kind: Kind,
    exe: &Path,
    get: impl Fn(&str) -> Result<String, String>,
    checked: impl Fn(&str, &str, &str) -> Result<String, String>,
) -> Option<Small> {
    let url = |name: &str| {
        let found = release.packages.iter().find(|p| p.name == name);
        found.map(|p| p.url.as_str())
    };
    let name = list_name(kind, &release.version)?;
    let sums = format!("{name}.sha256");
    let signature = get(url(&format!("{sums}{}", signature::ENDING))?).ok()?;
    let sha256 = checked(&name, &get(url(&sums)?).ok()?, &signature).ok()?;
    let list = get(url(&name)?).ok()?;
    if super::desktop::hex(&sha2::Sha256::digest(&list)) != sha256 {
        return None;
    }
    let list: List = serde_json::from_str(&list).ok()?;
    let package = kind.file_name(&release.version);
    list.patches.iter().find_map(|entry| {
        let makes = entry.packages.iter().find(|p| p.name == package)?;
        let url = url(&entry.file)?;
        fits(entry, exe).then(|| Small {
            url: url.to_string(),
            size: entry.sum.size,
            sha256: entry.sum.sha256.clone(),
            makes: makes.sum.sha256.clone(),
        })
    })
}

/// Makes `package` at `to` with the patch that was downloaded.
pub fn make(
    package: &Package,
    small: &Small,
    patch: &Path,
    exe: &Path,
    to: &Path,
    go_on: impl Fn() -> bool,
) -> Result<(), String> {
    let patch = std::fs::read(patch).map_err(|e| e.to_string())?;
    let patch = Patch::read(&patch[..])?;
    let made = patch.apply(&package.name, |name| installed(exe, name), to, go_on)?;
    if made.sha256 != small.makes {
        let _ = std::fs::remove_file(to);
        return Err("the small update made another package".into());
    }
    Ok(())
}
