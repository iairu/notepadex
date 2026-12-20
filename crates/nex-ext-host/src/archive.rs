//! Unpacking what `download-file` fetched.

use anyhow::{bail, Context as _, Result};
use std::io::Read;
use std::path::{Component, Path, PathBuf};

pub enum Kind {
    Plain,
    Gzip,
    GzipTar,
    Zip,
    Bzip2,
    Bzip2Tar,
}

pub fn extract(kind: Kind, body: Box<dyn Read + Send>, destination: &Path) -> Result<()> {
    if let Some(parent) = destination.parent() {
        std::fs::create_dir_all(parent)?;
    }
    match kind {
        Kind::Plain => write_file(destination, body),
        Kind::Gzip => write_file(destination, flate2::read::GzDecoder::new(body)),
        Kind::GzipTar => {
            std::fs::create_dir_all(destination)?;
            let mut archive = tar::Archive::new(flate2::read::GzDecoder::new(body));
            archive.set_preserve_permissions(true);
            for entry in archive.entries()? {
                let mut entry = entry?;
                let path = entry.path()?.into_owned();
                let Some(target) = inside(destination, &path) else {
                    continue;
                };
                if let Some(parent) = target.parent() {
                    std::fs::create_dir_all(parent)?;
                }
                entry
                    .unpack(&target)
                    .with_context(|| format!("unpacking {}", path.display()))?;
            }
            Ok(())
        }
        Kind::Zip => {
            let mut bytes = Vec::new();
            body.take(4 << 30).read_to_end(&mut bytes)?;
            std::fs::create_dir_all(destination)?;
            let mut zip = zip::ZipArchive::new(std::io::Cursor::new(bytes))?;
            for i in 0..zip.len() {
                let mut file = zip.by_index(i)?;
                let Some(name) = file.enclosed_name() else {
                    continue;
                };
                let target = destination.join(name);
                if file.is_dir() {
                    std::fs::create_dir_all(&target)?;
                    continue;
                }
                if let Some(parent) = target.parent() {
                    std::fs::create_dir_all(parent)?;
                }
                let mut out = std::fs::File::create(&target)?;
                std::io::copy(&mut file, &mut out)?;
                #[cfg(unix)]
                if let Some(mode) = file.unix_mode() {
                    use std::os::unix::fs::PermissionsExt;
                    // only the read/write/execute bits: never setuid, setgid
                    // or sticky from a downloaded archive
                    let _ = std::fs::set_permissions(
                        &target,
                        std::fs::Permissions::from_mode(mode & 0o777),
                    );
                }
            }
            Ok(())
        }
        Kind::Bzip2 | Kind::Bzip2Tar => bail!("bzip2 downloads are not supported yet"),
    }
}

fn write_file(destination: &Path, mut body: impl Read) -> Result<()> {
    let mut out = std::fs::File::create(destination)?;
    std::io::copy(&mut body, &mut out)?;
    Ok(())
}

/// `path` under `root`, or `None` when it would leave it.
fn inside(root: &Path, path: &Path) -> Option<PathBuf> {
    let mut out = root.to_path_buf();
    for c in path.components() {
        match c {
            Component::Normal(p) => out.push(p),
            Component::CurDir => {}
            _ => return None,
        }
    }
    Some(out)
}

pub fn make_executable(path: &Path) -> Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mut p = std::fs::metadata(path)?.permissions();
        p.set_mode(p.mode() | 0o755);
        std::fs::set_permissions(path, p)?;
    }
    let _ = path;
    Ok(())
}
