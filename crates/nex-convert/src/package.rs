//! Zip archives: .docx and .epub files, and websites to download.

use std::io::{Cursor, Read, Write};
use zip::write::SimpleFileOptions;
use zip::CompressionMethod;

/// The largest file read out of an archive, and all of them together: a
/// small archive can hold a huge one.
const MAX_FILE: u64 = 128 << 20;
const MAX_ALL: u64 = 512 << 20;

pub struct Builder(zip::ZipWriter<Cursor<Vec<u8>>>);

impl Default for Builder {
    fn default() -> Self {
        Self::new()
    }
}

impl Builder {
    pub fn new() -> Self {
        Builder(zip::ZipWriter::new(Cursor::new(Vec::new())))
    }

    fn put(&mut self, name: &str, bytes: &[u8], how: CompressionMethod) -> Result<(), String> {
        let options = SimpleFileOptions::default()
            .compression_method(how)
            .last_modified_time(zip::DateTime::default());
        self.0
            .start_file(name, options)
            .map_err(|e| e.to_string())?;
        self.0.write_all(bytes).map_err(|e| e.to_string())
    }

    pub fn add(&mut self, name: &str, bytes: &[u8]) -> Result<(), String> {
        self.put(name, bytes, CompressionMethod::Deflated)
    }

    /// Without compression: pictures, and the `mimetype` of an EPUB.
    pub fn store(&mut self, name: &str, bytes: &[u8]) -> Result<(), String> {
        self.put(name, bytes, CompressionMethod::Stored)
    }

    pub fn finish(self) -> Result<Vec<u8>, String> {
        self.0
            .finish()
            .map(Cursor::into_inner)
            .map_err(|e| e.to_string())
    }
}

pub struct Package<'a> {
    zip: zip::ZipArchive<Cursor<&'a [u8]>>,
    read: u64,
}

impl<'a> Package<'a> {
    pub fn open(bytes: &'a [u8]) -> Result<Self, String> {
        let zip = zip::ZipArchive::new(Cursor::new(bytes)).map_err(|e| e.to_string())?;
        Ok(Package { zip, read: 0 })
    }

    /// The file `name`; names differ in case in some archives.
    pub fn bytes(&mut self, name: &str) -> Option<Vec<u8>> {
        let name = name.trim_start_matches('/');
        let index = self.zip.index_for_name(name).or_else(|| {
            let found = self
                .zip
                .file_names()
                .flatten()
                .find(|n| n.eq_ignore_ascii_case(name))?
                .to_string();
            self.zip.index_for_name(&found)
        })?;
        let file = self.zip.by_index(index).ok()?;
        let limit = MAX_FILE.min(MAX_ALL.saturating_sub(self.read));
        let mut out = Vec::new();
        file.take(limit + 1).read_to_end(&mut out).ok()?;
        self.read += out.len() as u64;
        (out.len() as u64 <= limit).then_some(out)
    }

    pub fn text(&mut self, name: &str) -> Option<String> {
        self.bytes(name).map(|b| crate::html::decode(&b))
    }
}

/// `target` seen from the file `from`: `../media/a.png` from `word/x.xml`.
pub fn resolve(from: &str, target: &str) -> String {
    if let Some(t) = target.strip_prefix('/') {
        return t.to_string();
    }
    let mut parts: Vec<&str> = from.split('/').collect();
    parts.pop();
    for p in target.split('/') {
        match p {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            p => parts.push(p),
        }
    }
    parts.join("/")
}

/// Whether a picture may be called `name` in a folder with those `used`:
/// such names as [`media_name`] gives.
pub fn is_media_name(name: &str, bytes: &[u8], used: &[(String, Vec<u8>)]) -> bool {
    let Some((stem, ext)) = name.split_once('.') else {
        return false;
    };
    let kind = match crate::picture::Kind::of(bytes) {
        Some(k) => ext == k.extension(),
        None => KEPT.contains(&ext),
    };
    let fits = |c: char| c.is_alphanumeric() || matches!(c, '-' | '_');
    kind && (1..=80).contains(&stem.chars().count())
        && stem.chars().all(fits)
        && !used.iter().any(|(u, _)| u.eq_ignore_ascii_case(name))
}

/// Pictures of these kinds are kept as they are.
const KEPT: [&str; 6] = ["emf", "wmf", "tif", "tiff", "jxl", "avif"];

/// The file name of a picture at `path`, safe to write in a folder and
/// used once.
pub fn media_name(path: &str, bytes: &[u8], used: &[(String, Vec<u8>)]) -> Option<String> {
    let kind = crate::picture::Kind::of(bytes);
    let file = path.rsplit(['/', '\\']).next().unwrap_or(path);
    let (stem, ext) = file.rsplit_once('.').unwrap_or((file, ""));
    let ext = match kind {
        Some(k) => k.extension().to_string(),
        None if KEPT.contains(&ext.to_ascii_lowercase().as_str()) => ext.to_ascii_lowercase(),
        None => return None,
    };
    let stem: String = stem
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || matches!(c, '-' | '_') {
                c
            } else {
                '-'
            }
        })
        .take(60)
        .collect();
    let stem = if stem.is_empty() {
        "image".into()
    } else {
        stem
    };
    let mut name = format!("{stem}.{ext}");
    let mut n = 1;
    while used.iter().any(|(u, _)| u.eq_ignore_ascii_case(&name)) {
        n += 1;
        name = format!("{stem}-{n}.{ext}");
    }
    Some(name)
}
