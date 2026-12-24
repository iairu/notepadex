//! The `.tar.gz` files that extensions are downloaded as, in memory: what
//! the web app unpacks, and packs of a folder with a dev extension.

use std::io::Read;
use std::path::{Component, Path, PathBuf};

/// The most an extension unpacks to.
const MAX_BYTES: u64 = 256 * 1024 * 1024;

/// The files in `archive`, by their paths in the extension. Paths that
/// lead out of it, and links, are left out.
pub fn files(archive: &[u8]) -> Result<Vec<(PathBuf, Vec<u8>)>, String> {
    let unpacked = flate2::read::GzDecoder::new(archive).take(MAX_BYTES + 1);
    let mut tar = tar::Archive::new(unpacked);
    let mut out = Vec::new();
    let mut total = 0;
    let failed = |e: std::io::Error| format!("the archive cannot be read: {e}");
    for entry in tar.entries().map_err(failed)? {
        let mut entry = entry.map_err(failed)?;
        if !entry.header().entry_type().is_file() {
            continue;
        }
        let path = entry.path().map_err(failed)?.into_owned();
        let Some(path) = inside(&path) else { continue };
        total += entry.size();
        if total > MAX_BYTES {
            return Err("the extension is too large".into());
        }
        let mut bytes = Vec::new();
        entry.read_to_end(&mut bytes).map_err(failed)?;
        out.push((path, bytes));
    }
    Ok(out)
}

/// An archive of `files`.
pub fn pack(files: &[(PathBuf, Vec<u8>)]) -> Result<Vec<u8>, String> {
    let gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
    let mut tar = tar::Builder::new(gz);
    let write = |tar: &mut tar::Builder<_>| -> std::io::Result<()> {
        for (path, bytes) in files {
            let mut header = tar::Header::new_gnu();
            header.set_size(bytes.len() as u64);
            header.set_mode(0o644);
            tar.append_data(&mut header, path, bytes.as_slice())?;
        }
        Ok(())
    };
    write(&mut tar).map_err(|e| e.to_string())?;
    let gz = tar.into_inner().map_err(|e| e.to_string())?;
    gz.finish().map_err(|e| e.to_string())
}

/// `path` without `.`; none when it is absolute or climbs out with `..`.
fn inside(path: &Path) -> Option<PathBuf> {
    let mut out = PathBuf::new();
    for c in path.components() {
        match c {
            Component::Normal(n) => out.push(n),
            Component::CurDir => {}
            _ => return None,
        }
    }
    (!out.as_os_str().is_empty()).then_some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn packs_and_unpacks() {
        let files = vec![
            (PathBuf::from("extension.toml"), b"id = \"x\"".to_vec()),
            (PathBuf::from("themes/a.json"), vec![0; 5000]),
        ];
        assert_eq!(super::files(&pack(&files).unwrap()).unwrap(), files);
        assert!(super::files(b"not an archive").is_err());
    }

    #[test]
    fn paths_stay_inside() {
        assert_eq!(inside(Path::new("./a/./b")), Some("a/b".into()));
        assert_eq!(inside(Path::new("a/../../b")), None);
        assert_eq!(inside(Path::new("/etc/passwd")), None);
        assert_eq!(inside(Path::new(".")), None);
    }
}
