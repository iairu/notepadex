//! The speech models on offer, and downloading them: Whisper, trained and
//! published by OpenAI (Apache 2.0 and MIT), as converted to ONNX by the
//! onnx-community on Hugging Face. Each file is pinned to a revision and
//! checked against its SHA-256 before it is used.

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

pub struct ModelInfo {
    /// The name of its folder and in the settings.
    pub id: &'static str,
    pub title: &'static str,
    pub note: &'static str,
    /// Whether it can write English for another language.
    pub translates: bool,
    repository: &'static str,
    revision: &'static str,
    pub files: [File; 4],
}

const ENCODER: &str = "encoder.onnx";
const DECODER: &str = "decoder.onnx";
const TOKENIZER: &str = "tokenizer.json";
const GENERATION: &str = "generation_config.json";

const fn file(name: &'static str, path: &'static str, size: u64, sha256: &'static str) -> File {
    File {
        name,
        path,
        size,
        sha256,
    }
}

const ENCODER_PATH: &str = "onnx/encoder_model_int8.onnx";
const DECODER_PATH: &str = "onnx/decoder_model_merged_int8.onnx";
/// The three smaller models share it.
const WORDS: File = file(
    TOKENIZER,
    TOKENIZER,
    2_480_466,
    "27fc476bfe7f17299480be2273fc0608e4d5a99aba2ab5dec5374b4482d1a566",
);

pub static MODELS: &[ModelInfo] = &[
    ModelInfo {
        id: "tiny",
        title: "Tiny",
        note: "For slow computers. Best in English.",
        translates: true,
        repository: "onnx-community/whisper-tiny",
        revision: "ff4177021cc41f7db950912b73ea4fdf7d01d8e7",
        files: [
            file(
                ENCODER,
                ENCODER_PATH,
                10_124_977,
                "03ff3c99ce804f79a42afd6212c9492eb75e55625926de66f8fc192e9567d336",
            ),
            file(
                DECODER,
                DECODER_PATH,
                30_719_241,
                "25e807a962b6349356d0ea5d0dfe530b7e5bf0e2a484aeca0359d03143faddd3",
            ),
            WORDS,
            file(
                GENERATION,
                GENERATION,
                3_772,
                "f5c67e5a4f7102f8cb4d058bc95da276bbc19eeec997267c3bb0f25ef68facd1",
            ),
        ],
    },
    ModelInfo {
        id: "base",
        title: "Base",
        note: "Quick. Good in English and other widely spoken languages.",
        translates: true,
        repository: "onnx-community/whisper-base",
        revision: "27a07b4b52b3a4c5886134bb4320e93e1a4bbc7c",
        files: [
            file(
                ENCODER,
                ENCODER_PATH,
                23_201_297,
                "ca6177401f86a2c6b4dc5f7fc02fbca680678906bd0c22f6d89f0b80f124253f",
            ),
            file(
                DECODER,
                DECODER_PATH,
                53_693_315,
                "fa3ef9902734ce5ae6f9ef2bdb2ba9a6c4b5785b09f4f420ce036573dc9d090b",
            ),
            WORDS,
            file(
                GENERATION,
                GENERATION,
                3_832,
                "61070cf8de25b1e9256e8e102ded49d8d24a8369ed36ef84fdf21549e68125a0",
            ),
        ],
    },
    ModelInfo {
        id: "small",
        title: "Small",
        note: "More accurate, about three times slower than Base. Good in most languages.",
        translates: true,
        repository: "onnx-community/whisper-small",
        revision: "36050c46d777d46dc4b5f43f6d90574fc38f8732",
        files: [
            file(
                ENCODER,
                ENCODER_PATH,
                92_326_127,
                "2601c9eb2d345c5916d4576d36f663a7c96589740fb2273828c48c3fc2c7db75",
            ),
            file(
                DECODER,
                DECODER_PATH,
                156_750_845,
                "ec07c3cbb64172c39791e26ee870a65ac22b458c36722bfe2776b3dbf741e0c9",
            ),
            WORDS,
            file(
                GENERATION,
                GENERATION,
                3_893,
                "f538b28220c6a6d6f1af1458d4141cacb4ef4963df3de98a19490440c412ddf0",
            ),
        ],
    },
    ModelInfo {
        id: "large-v3-turbo",
        title: "Large v3 Turbo",
        note: "The most accurate in every language. Slow, and needs 2 GB of memory: best for audio files.",
        translates: false,
        repository: "onnx-community/whisper-large-v3-turbo",
        revision: "360ebcde2559d60bb474678be3c1de9ef347d01a",
        files: [
            file(
                ENCODER,
                ENCODER_PATH,
                644_822_094,
                "e44c0d5cfcc6ad283011602a738fa28dfa1ad7f7540c9503205479072a9cc1ef",
            ),
            file(
                DECODER,
                DECODER_PATH,
                439_936_716,
                "61481bd3be3a445d5a4b9070e8f8b2c6cc4fbbbbdc9f0e7ed048a132b8b84e0d",
            ),
            file(
                TOKENIZER,
                TOKENIZER,
                2_480_617,
                "6d8cbd7cd0d8d5815e478dac67b85a26bbe77c1f5e0c6d76d1ce2abc0e5f21ca",
            ),
            file(
                GENERATION,
                GENERATION,
                3_897,
                "16f95291d2f47c944d3c2b19390bba7965666555c1ea2a0bdc850d1fab45612f",
            ),
        ],
    },
];

/// The model of the settings' `id`.
pub fn find(id: &str) -> Option<&'static ModelInfo> {
    MODELS.iter().find(|m| m.id == id)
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

impl ModelInfo {
    /// The size of the download in bytes.
    pub fn size(&self) -> u64 {
        self.files.iter().map(|f| f.size).sum()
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

    pub fn load(&self, models: &Path) -> Result<crate::whisper::Whisper, String> {
        let at = |name: &str| self.folder(models).join(name);
        crate::whisper::Whisper::load(&at(ENCODER), &at(DECODER), &at(TOKENIZER), &at(GENERATION))
    }

    /// Deletes the model's files, and its folder when nothing else is in it.
    pub fn delete(&self, models: &Path) -> std::io::Result<()> {
        let folder = self.folder(models);
        for f in &self.files {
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
        for f in &self.files {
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
            .map_err(|e| failed(format!("the speech model could not be downloaded: {e}")))?;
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
        let dir = std::env::temp_dir().join(format!("nex-speech-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    /// SHA-256 of b"hello".
    const HELLO: &str = "2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824";

    fn small() -> ModelInfo {
        ModelInfo {
            id: "test",
            title: "",
            note: "",
            translates: false,
            repository: "",
            revision: "",
            files: [
                file("a", "x/a", 5, HELLO),
                file("b", "b", 5, HELLO),
                file("c", "c", 5, HELLO),
                file("d", "d", 5, HELLO),
            ],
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

    #[test]
    fn the_models_are_told_apart() {
        for m in MODELS {
            assert!(std::ptr::eq(find(m.id).unwrap(), m));
            assert!(m.files.iter().all(|f| f.sha256.len() == 64 && f.size > 0));
        }
        assert!(find("huge").is_none());
    }
}
