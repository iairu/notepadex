//! nppPluginList: the list of Notepad++ plugins Plugins Admin offers
//! (`pl.x64.json` of notepad-plus-plus/nppPluginList), and installing,
//! updating and removing them as Notepad++'s updater does: the zip of a
//! plugin, checked against its SHA-256 id, unpacked into
//! `plugins\<folder-name>` of the settings folder. A loaded DLL cannot be
//! deleted, so removals wait for the next start.

use std::path::{Path, PathBuf};

/// One plugin of the list.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Entry {
    /// The folder (and DLL) name: `ComparePlus`.
    pub folder: String,
    pub name: String,
    pub version: String,
    /// SHA-256 of the zip.
    pub id: String,
    /// The zip's URL.
    pub repository: String,
    pub description: String,
    pub author: String,
    pub homepage: String,
    /// `npp-compatible-versions`: `[8.3,]`, `[,8.2]`, `[4.2,6.6.9]`.
    pub compatible: String,
}

/// The list for this machine's architecture.
pub fn url() -> &'static str {
    if cfg!(target_arch = "aarch64") {
        "https://raw.githubusercontent.com/notepad-plus-plus/nppPluginList/master/src/pl.arm64.json"
    } else {
        "https://raw.githubusercontent.com/notepad-plus-plus/nppPluginList/master/src/pl.x64.json"
    }
}

/// The plugins of a `pl.*.json`.
pub fn parse(json: &str) -> Result<Vec<Entry>, String> {
    let v: serde_json::Value = serde_json::from_str(json).map_err(|e| e.to_string())?;
    let list = v
        .get("npp-plugins")
        .and_then(|l| l.as_array())
        .ok_or("The plugin list has no plugins.")?;
    let s = |e: &serde_json::Value, k: &str| {
        e.get(k)
            .and_then(|x| x.as_str())
            .unwrap_or_default()
            .to_string()
    };
    Ok(list
        .iter()
        .map(|e| Entry {
            folder: s(e, "folder-name"),
            name: s(e, "display-name"),
            version: s(e, "version"),
            id: s(e, "id").to_lowercase(),
            repository: s(e, "repository"),
            description: s(e, "description"),
            author: s(e, "author"),
            homepage: s(e, "homepage"),
            compatible: s(e, "npp-compatible-versions"),
        })
        .filter(|e| !e.folder.is_empty() && !e.repository.is_empty())
        .collect())
}

/// A version as numbers: "1.8.8" is [1, 8, 8].
fn numbers(v: &str) -> Vec<u32> {
    v.trim()
        .split(['.', ','])
        .map(|p| p.trim().parse().unwrap_or(0))
        .collect()
}

/// Compares two versions, missing parts being 0.
pub fn compare(a: &str, b: &str) -> std::cmp::Ordering {
    let (a, b) = (numbers(a), numbers(b));
    for i in 0..a.len().max(b.len()) {
        let o = a.get(i).unwrap_or(&0).cmp(b.get(i).unwrap_or(&0));
        if o.is_ne() {
            return o;
        }
    }
    std::cmp::Ordering::Equal
}

/// The Notepad++ version NotepadEX stands for, as the list writes them.
pub fn npp_version() -> String {
    let (major, minor) = super::NPP_VERSION;
    let digits: Vec<String> = minor.to_string().chars().map(String::from).collect();
    format!("{major}.{}", digits.join("."))
}

/// Whether `spec` (`[min,max]`, either end left out) holds `version`.
pub fn compatible(spec: &str, version: &str) -> bool {
    let inner = spec.trim().trim_start_matches('[').trim_end_matches(']');
    if inner.trim().is_empty() {
        return true;
    }
    let (lo, hi) = inner.split_once(',').unwrap_or((inner, inner));
    (lo.trim().is_empty() || compare(version, lo).is_ge())
        && (hi.trim().is_empty() || compare(version, hi).is_le())
}

/// The file that holds the version NotepadEX installed, in the plugin's
/// folder.
const VERSION_FILE: &str = ".notepadex-version";
/// Folders to delete at the next start, one per line.
const REMOVE_FILE: &str = ".notepadex-remove";

/// The version of an installed plugin, when NotepadEX installed it.
pub fn installed_version(dll: &Path) -> Option<String> {
    let dir = dll.parent()?;
    std::fs::read_to_string(dir.join(VERSION_FILE))
        .ok()
        .map(|v| v.trim().to_string())
}

/// Downloads `entry`, checks it and unpacks it into `root\<folder-name>`,
/// replacing what was there.
#[cfg(not(target_arch = "wasm32"))]
pub fn install(entry: &Entry, root: &Path) -> Result<(), String> {
    let bytes = download(&entry.repository)?;
    unpack(entry, &bytes, root)
}

#[cfg(not(target_arch = "wasm32"))]
fn download(url: &str) -> Result<Vec<u8>, String> {
    use std::io::Read as _;
    let resp = ureq::get(url).call().map_err(|e| format!("{url}: {e}"))?;
    let mut bytes = Vec::new();
    resp.into_reader()
        .take(200 << 20)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    Ok(bytes)
}

/// Fetches the list.
#[cfg(not(target_arch = "wasm32"))]
pub fn fetch() -> Result<Vec<Entry>, String> {
    let bytes = download(url())?;
    parse(&String::from_utf8_lossy(&bytes))
}

/// Unpacks a downloaded zip after checking its SHA-256.
#[cfg(not(target_arch = "wasm32"))]
pub fn unpack(entry: &Entry, bytes: &[u8], root: &Path) -> Result<(), String> {
    use sha2::Digest as _;
    let hash: String = sha2::Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    if !entry.id.is_empty() && hash != entry.id {
        return Err(format!(
            "{}: the download does not match the plugin list (SHA-256 {hash}).",
            entry.name
        ));
    }
    if entry.folder.contains(['/', '\\', '.']) {
        return Err(format!("{}: bad folder name", entry.folder));
    }
    let dir = root.join(&entry.folder);
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(bytes))
        .map_err(|e| format!("{}: {e}", entry.name))?;
    // a plugin being updated is loaded: its DLL cannot be replaced, but it
    // can be renamed out of the way
    if dir.exists() {
        let dll = dir.join(format!("{}.dll", entry.folder));
        if dll.exists() && std::fs::remove_file(&dll).is_err() {
            let old = dir.join(format!("{}.dll.old", entry.folder));
            let _ = std::fs::remove_file(&old);
            std::fs::rename(&dll, &old).map_err(|e| e.to_string())?;
            schedule(root, &format!("{}/{}.dll.old", entry.folder, entry.folder));
        }
    }
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    for i in 0..zip.len() {
        let mut f = zip.by_index(i).map_err(|e| e.to_string())?;
        let Some(name) = f.enclosed_name() else {
            continue;
        };
        let out = dir.join(name);
        if f.is_dir() {
            std::fs::create_dir_all(&out).map_err(|e| e.to_string())?;
            continue;
        }
        if let Some(p) = out.parent() {
            std::fs::create_dir_all(p).map_err(|e| e.to_string())?;
        }
        let mut w = std::fs::File::create(&out).map_err(|e| format!("{}: {e}", out.display()))?;
        std::io::copy(&mut f, &mut w).map_err(|e| e.to_string())?;
    }
    std::fs::write(dir.join(VERSION_FILE), &entry.version).map_err(|e| e.to_string())?;
    Ok(())
}

/// Removes `root\<folder>` at the next start, before plugins load.
pub fn schedule(root: &Path, folder: &str) {
    let file = root.join(REMOVE_FILE);
    let mut list = std::fs::read_to_string(&file).unwrap_or_default();
    if !list.lines().any(|l| l == folder) {
        list.push_str(folder);
        list.push('\n');
        let _ = std::fs::create_dir_all(root);
        let _ = std::fs::write(file, list);
    }
}

/// The removals [`schedule`] asked for; done before plugins load.
pub fn apply_removals(root: &Path) {
    let file = root.join(REMOVE_FILE);
    let Ok(list) = std::fs::read_to_string(&file) else {
        return;
    };
    let mut left = String::new();
    for rel in list.lines().filter(|l| !l.is_empty()) {
        if rel.split(['/', '\\']).any(|p| p == ".." || p.is_empty()) {
            continue;
        }
        let path: PathBuf = root.join(rel);
        let gone = if path.is_dir() {
            std::fs::remove_dir_all(&path)
        } else {
            std::fs::remove_file(&path)
        };
        if gone.is_err() && path.exists() {
            left.push_str(rel);
            left.push('\n');
        }
    }
    if left.is_empty() {
        let _ = std::fs::remove_file(file);
    } else {
        let _ = std::fs::write(file, left);
    }
}

/// Whether `folder` waits to be removed.
pub fn removing(root: &Path, folder: &str) -> bool {
    std::fs::read_to_string(root.join(REMOVE_FILE))
        .is_ok_and(|l| l.lines().any(|l| l.eq_ignore_ascii_case(folder)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn list_and_versions() {
        let json = r#"{"npp-plugins":[{"folder-name":"ComparePlus","display-name":"ComparePlus","version":"2.0.2","id":"ABC","repository":"https://x/y.zip","npp-compatible-versions":"[8.3,]"},{"folder-name":"","repository":"z"}]}"#;
        let l = parse(json).unwrap();
        assert_eq!(l.len(), 1);
        assert_eq!(l[0].id, "abc");
        assert!(compare("1.10", "1.9").is_gt());
        assert!(compare("2.0", "2.0.0").is_eq());
        let v = npp_version();
        assert_eq!(v, "8.9.9.1");
        assert!(compatible("[8.3,]", &v));
        assert!(!compatible("[,8.2]", &v));
        assert!(compatible("", &v));
        assert!(!compatible("[4.2,6.6.9]", &v));
    }

    #[test]
    fn unpack_checks_and_removes() {
        use std::io::Write as _;
        let dir = std::env::temp_dir().join(format!("nex-npp-list-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut buf = std::io::Cursor::new(Vec::new());
        {
            let mut z = zip::ZipWriter::new(&mut buf);
            let o = zip::write::SimpleFileOptions::default();
            z.start_file("Demo.dll", o).unwrap();
            z.write_all(b"MZ").unwrap();
            z.start_file("../evil.txt", o).unwrap();
            z.write_all(b"no").unwrap();
            z.finish().unwrap();
        }
        let bytes = buf.into_inner();
        let mut e = Entry {
            folder: "Demo".into(),
            name: "Demo".into(),
            version: "1.2".into(),
            id: "00".into(),
            ..Default::default()
        };
        assert!(unpack(&e, &bytes, &dir).is_err());
        use sha2::Digest as _;
        e.id = sha2::Sha256::digest(&bytes)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        unpack(&e, &bytes, &dir).unwrap();
        let dll = dir.join("Demo").join("Demo.dll");
        assert!(dll.is_file());
        assert!(!dir.join("evil.txt").exists());
        assert_eq!(installed_version(&dll).as_deref(), Some("1.2"));
        schedule(&dir, "Demo");
        assert!(removing(&dir, "Demo"));
        apply_removals(&dir);
        assert!(!dir.join("Demo").exists());
        assert!(!removing(&dir, "Demo"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
