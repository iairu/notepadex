//! Models that are downloaded when the user asks for them (speech in
//! nex-speech, completions and search in nex-offline): each file is pinned
//! to a revision on Hugging Face and checked against its SHA-256 before it
//! is used.

use sha2::{Digest, Sha256};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

/// One file of a model: its name here, its path there, its size and its
/// SHA-256.
pub struct File {
    pub name: &'static str,
    path: &'static str,
    pub size: u64,
    sha256: &'static str,
}

pub const fn file(name: &'static str, path: &'static str, size: u64, sha256: &'static str) -> File {
    File {
        name,
        path,
        size,
        sha256,
    }
}

/// The files of a model and where they are.
pub struct Package {
    /// The name of its folder and in the settings.
    pub id: &'static str,
    /// On huggingface.co.
    pub repository: &'static str,
    pub revision: &'static str,
    pub files: &'static [File],
}

/// Why a download ended early.
#[derive(Debug, Clone, PartialEq)]
pub enum Stop {
    Cancelled,
    Failed(String),
}

fn failed(e: impl std::fmt::Display) -> Stop {
    Stop::Failed(e.to_string())
}

impl Package {
    /// The size of the download in bytes.
    pub fn size(&self) -> u64 {
        self.files.iter().map(|f| f.size).sum()
    }

    /// Whether the files are described as they have to be.
    pub fn is_whole(&self) -> bool {
        self.revision.len() == 40 && (self.files.iter()).all(|f| f.sha256.len() == 64 && f.size > 0)
    }

    /// Its folder in the folder of the models.
    pub fn folder(&self, models: &Path) -> PathBuf {
        models.join(self.id)
    }

    /// Whether all of it is there (its contents were checked when it was
    /// downloaded).
    pub fn ready(&self, models: &Path) -> bool {
        let folder = self.folder(models);
        self.files.iter().all(|f| {
            std::fs::metadata(folder.join(f.name)).is_ok_and(|m| m.is_file() && m.len() == f.size)
        })
    }

    /// Whether some of it was downloaded, but not all.
    pub fn begun(&self, models: &Path) -> bool {
        let folder = self.folder(models);
        !self.ready(models)
            && (self.files.iter())
                .any(|f| folder.join(f.name).exists() || part(&folder, f).exists())
    }

    /// Deletes the model's files, and its folder when nothing else is in it.
    pub fn delete(&self, models: &Path) -> std::io::Result<()> {
        let folder = self.folder(models);
        for f in self.files {
            for path in [folder.join(f.name), part(&folder, f)] {
                match std::fs::remove_file(path) {
                    Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e),
                    _ => {}
                }
            }
        }
        let _ = std::fs::remove_dir(folder);
        Ok(())
    }

    /// Downloads what is missing. `progress` gets the bytes there are so
    /// far, and returns false to cancel. What was downloaded is kept, and a
    /// later download goes on from there.
    pub fn download(
        &self,
        models: &Path,
        progress: &mut dyn FnMut(u64) -> bool,
    ) -> Result<(), Stop> {
        let base = format!(
            "https://huggingface.co/{}/resolve/{}/",
            self.repository, self.revision
        );
        self.download_from(&base, models, progress)
    }

    fn download_from(
        &self,
        base: &str,
        models: &Path,
        progress: &mut dyn FnMut(u64) -> bool,
    ) -> Result<(), Stop> {
        let folder = self.folder(models);
        std::fs::create_dir_all(&folder).map_err(failed)?;
        let mut before = 0;
        for f in self.files {
            let path = folder.join(f.name);
            if !std::fs::metadata(&path).is_ok_and(|m| m.len() == f.size) {
                let url = format!("{base}{}", f.path);
                fetch(&url, f, &part(&folder, f), &mut |n| progress(before + n))?;
                std::fs::rename(part(&folder, f), &path).map_err(failed)?;
            }
            before += f.size;
            if !progress(before) {
                return Err(Stop::Cancelled);
            }
        }
        Ok(())
    }
}

fn part(folder: &Path, f: &File) -> PathBuf {
    folder.join(format!("{}.part", f.name))
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Downloads one file to `part`, after what `part` already holds, and
/// checks it.
fn fetch(
    url: &str,
    f: &File,
    part: &Path,
    progress: &mut dyn FnMut(u64) -> bool,
) -> Result<(), Stop> {
    let mut hash = Sha256::new();
    let mut buffer = vec![0u8; 1 << 16];
    let mut have = 0u64;
    if let Ok(mut old) = std::fs::File::open(part) {
        loop {
            let n = old.read(&mut buffer).map_err(failed)?;
            if n == 0 {
                break;
            }
            hash.update(&buffer[..n]);
            have += n as u64;
        }
    }
    if have > f.size {
        hash = Sha256::new();
        have = 0;
    }
    if have < f.size {
        // no limit on the whole: large files on slow lines take long
        let agent = ureq::AgentBuilder::new()
            .timeout_connect(std::time::Duration::from_secs(30))
            .timeout_read(std::time::Duration::from_secs(60))
            .try_proxy_from_env(url.starts_with("https:"))
            .build();
        let mut request = agent.get(url);
        if have > 0 {
            request = request.set("Range", &format!("bytes={have}-"));
        }
        let response = request
            .call()
            .map_err(|e| failed(format!("the model could not be downloaded: {e}")))?;
        if have > 0 && response.status() != 206 {
            // the server starts over
            hash = Sha256::new();
            have = 0;
        }
        let mut out = std::fs::OpenOptions::new()
            .create(true)
            .write(true)
            .append(have > 0)
            .truncate(have == 0)
            .open(part)
            .map_err(failed)?;
        let mut body = response.into_reader().take(f.size - have + 1);
        loop {
            if !progress(have) {
                return Err(Stop::Cancelled);
            }
            let n = body
                .read(&mut buffer)
                .map_err(|e| failed(format!("the download was cut off: {e}")))?;
            if n == 0 {
                break;
            }
            out.write_all(&buffer[..n]).map_err(failed)?;
            hash.update(&buffer[..n]);
            have += n as u64;
        }
        out.flush().map_err(failed)?;
    }
    if have < f.size {
        return Err(failed("the download was cut off"));
    }
    if have != f.size || hex(&hash.finalize()) != f.sha256 {
        // not what it should be: from the start next time
        let _ = std::fs::remove_file(part);
        return Err(failed(format!("{} is damaged: download it again", f.name)));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader};

    fn folder(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("nex-models-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    /// SHA-256 of b"hello".
    const HELLO: &str = "2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824";

    const FILES: &[File] = &[
        file("a", "x/a", 5, HELLO),
        file("b", "b", 5, HELLO),
        file("c", "c", 5, HELLO),
        file("d", "d", 5, HELLO),
    ];

    fn small() -> Package {
        Package {
            id: "test",
            repository: "",
            revision: "",
            files: FILES,
        }
    }

    /// Answers `answers.len()` requests with a body each; gives back the
    /// Range headers it got.
    fn serve(answers: Vec<(u16, &'static str)>) -> (String, std::thread::JoinHandle<Vec<String>>) {
        let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}/", server.local_addr().unwrap());
        let thread = std::thread::spawn(move || {
            let mut ranges = Vec::new();
            for (status, body) in answers {
                let (mut stream, _) = server.accept().unwrap();
                let mut range = String::new();
                for line in BufReader::new(stream.try_clone().unwrap()).lines() {
                    let line = line.unwrap();
                    if line.is_empty() {
                        break;
                    }
                    if line.to_lowercase().starts_with("range:") {
                        range = line[6..].trim().to_string();
                    }
                }
                ranges.push(range);
                write!(
                    stream,
                    "HTTP/1.1 {status} OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                )
                .unwrap();
            }
            ranges
        });
        (base, thread)
    }

    #[test]
    fn downloads_and_deletes() {
        let dir = folder("whole");
        let (base, server) = serve(vec![(200, "hello"); 4]);
        let mut seen = Vec::new();
        let m = small();
        assert!(!m.ready(&dir));
        m.download_from(&base, &dir, &mut |n| {
            seen.push(n);
            true
        })
        .unwrap();
        assert_eq!(server.join().unwrap(), [""; 4]);
        assert_eq!(seen.last(), Some(&m.size()));
        assert!(m.ready(&dir));
        // nothing is downloaded twice
        m.download_from("http://127.0.0.1:1/", &dir, &mut |_| true)
            .unwrap();
        m.delete(&dir).unwrap();
        assert!(!m.folder(&dir).exists());
        // nothing to delete is fine
        m.delete(&dir).unwrap();
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn goes_on_where_it_stopped() {
        let dir = folder("resume");
        let m = small();
        std::fs::create_dir_all(m.folder(&dir)).unwrap();
        std::fs::write(m.folder(&dir).join("a.part"), "hel").unwrap();
        let (base, server) = serve(vec![
            (206, "lo"),
            (200, "hello"),
            (200, "hello"),
            (200, "hello"),
        ]);
        m.download_from(&base, &dir, &mut |_| true).unwrap();
        assert_eq!(server.join().unwrap(), ["bytes=3-", "", "", ""]);
        assert_eq!(std::fs::read(m.folder(&dir).join("a")).unwrap(), b"hello");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_wrong_file_is_refused() {
        let dir = folder("wrong");
        let m = small();
        for body in ["jello", "hello, and more"] {
            let (base, server) = serve(vec![(200, body)]);
            let r = m.download_from(&base, &dir, &mut |_| true);
            assert!(matches!(r, Err(Stop::Failed(e)) if e.contains("damaged")));
            server.join().unwrap();
            assert!(!m.folder(&dir).join("a").exists());
            assert!(!m.folder(&dir).join("a.part").exists());
        }
        // a short one is kept, to go on from
        let (base, server) = serve(vec![(200, "he")]);
        let r = m.download_from(&base, &dir, &mut |_| true);
        assert!(matches!(r, Err(Stop::Failed(e)) if e.contains("cut off")));
        server.join().unwrap();
        assert!(m.folder(&dir).join("a.part").exists());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn cancels() {
        let dir = folder("cancel");
        let (base, server) = serve(vec![(200, "hello")]);
        let r = small().download_from(&base, &dir, &mut |_| false);
        assert_eq!(r, Err(Stop::Cancelled));
        let _ = server.join();
        let _ = std::fs::remove_dir_all(dir);
    }
}
