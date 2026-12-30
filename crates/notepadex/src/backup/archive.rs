//! Writing a backup, and reading one.

use super::{
    clean_rel, part_of, Manifest, Part, Progress, Root, Roots, CANCELLED, KEYS, KNOWN, LOCKED,
    MANIFEST, NO_BACKUP,
};
use crate::vault;
use nex_core::age;
use nex_core::seal::{self, KeyId};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::fs::File;
use std::io::{self, BufReader, BufWriter, Read};
use std::path::{Path, PathBuf};
use std::time::Duration;

type Tar<W> = tar::Builder<flate2::write::GzEncoder<age::Writer<BufWriter<W>>>>;

/// The files up to this size are read at once, so that one that grows
/// meanwhile does no harm.
const SMALL: u64 = 8 << 20;

/// A file for the backup.
struct Item {
    root: Root,
    rel: String,
    path: PathBuf,
    size: u64,
    part: Part,
}

impl Item {
    fn name(&self) -> String {
        format!("{}/{}", self.root.key(), self.rel)
    }
}

/// How a backup went.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Report {
    pub files: usize,
    /// The size of the backup.
    pub bytes: u64,
    /// Sealed content whose key cannot be read: it opens on no other
    /// computer.
    pub no_key: usize,
    /// Passwords that could not be read.
    pub no_password: usize,
}

// ----- which files ----------------------------------------------------------

fn list(roots: &Roots) -> Vec<Item> {
    let mut out = Vec::new();
    for root in Root::ALL {
        if let Some(dir) = roots.of(root) {
            walk(roots, root, dir, "", &mut out);
        }
    }
    out
}

fn walk(roots: &Roots, root: Root, dir: &Path, at: &str, out: &mut Vec<Item>) {
    let entries = std::fs::read_dir(dir).into_iter().flatten().flatten();
    let mut entries: Vec<_> = entries.collect();
    entries.sort_by_key(|e| e.file_name());
    for e in entries {
        let Ok(name) = e.file_name().into_string() else {
            continue;
        };
        let known = root != Root::Settings || roots.own || KNOWN.contains(&name.as_str());
        if at.is_empty() && !known {
            continue;
        }
        let rel = format!("{at}{name}");
        let is_link = e.file_type().is_ok_and(|t| t.is_symlink());
        // a settings file may be a link into a folder of dotfiles
        let Ok(meta) = std::fs::metadata(e.path()) else {
            continue;
        };
        if meta.is_dir() {
            // (a folder that is a link could lead back here)
            if !is_link && may_have_parts(root, &rel) {
                walk(roots, root, &e.path(), &format!("{rel}/"), out);
            }
        } else if let Some(part) = part_of(root, &rel).filter(|_| meta.is_file()) {
            if clean_rel(&rel).is_some() {
                out.push(Item {
                    root,
                    rel,
                    path: e.path(),
                    size: meta.len(),
                    part,
                });
            }
        }
    }
}

/// Whether to look into a folder: not into downloads, which are large.
fn may_have_parts(root: Root, dir: &str) -> bool {
    match (root, dir) {
        (Root::Local, "terminal" | "keys") | (Root::Settings, "plugins") => true,
        _ => part_of(root, &format!("{dir}/x")).is_some(),
    }
}

/// How large each part is now.
pub fn sizes(roots: &Roots) -> BTreeMap<Part, u64> {
    let mut sizes = BTreeMap::new();
    for item in list(roots) {
        *sizes.entry(item.part).or_default() += item.size;
    }
    sizes
}

// ----- writing --------------------------------------------------------------

/// What a backup is encrypted with.
#[derive(Clone, Copy)]
pub enum Lock<'a> {
    Password(&'a str),
    /// Made of a password earlier ([`super::auto`]).
    Kept(&'a age::Sealer),
}

/// Where a backup is written before it has its name.
pub fn part_file(dest: &Path) -> PathBuf {
    let mut part = dest.as_os_str().to_owned();
    part.push(".part");
    PathBuf::from(part)
}

/// Writes the parts to `dest`, which is replaced once the new file was read
/// back.
pub fn write(
    roots: &Roots,
    parts: &BTreeSet<Part>,
    dest: &Path,
    password: &str,
    progress: &Progress,
) -> Result<Report, String> {
    write_with(roots, parts, dest, Lock::Password(password), progress)
}

pub fn write_with(
    roots: &Roots,
    parts: &BTreeSet<Part>,
    dest: &Path,
    lock: Lock<'_>,
    progress: &Progress,
) -> Result<Report, String> {
    if vault::locked() {
        return Err(LOCKED.into());
    }
    let part = part_file(dest);
    let written = write_new(roots, parts, &part, lock, progress).and_then(|report| {
        nex_core::safe_write::rename(&part, dest)?;
        Ok(report)
    });
    if written.is_err() {
        let _ = std::fs::remove_file(&part);
    }
    written.map_err(|e| e.to_string())
}

fn write_new(
    roots: &Roots,
    parts: &BTreeSet<Part>,
    path: &Path,
    lock: Lock<'_>,
    progress: &Progress,
) -> io::Result<Report> {
    let mut items = list(roots);
    items.retain(|i| parts.contains(&i.part));
    // written, and read once more
    let total: u64 = items.iter().map(|i| i.size).sum();
    progress.total.store(total * 2, super::Relaxed);

    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let file = BufWriter::new(options.open(path)?);
    let file = match lock {
        Lock::Password(password) => age::Writer::new(file, password)?,
        Lock::Kept(sealer) => age::Writer::of(file, sealer)?,
    };
    let gz = flate2::write::GzEncoder::new(file, flate2::Compression::fast());
    let mut out = Out {
        tar: tar::Builder::new(gz),
        progress,
        keys: BTreeSet::new(),
        names: BTreeSet::new(),
    };
    let manifest = Manifest::here(roots, parts).to_text();
    out.bytes(MANIFEST, manifest.as_bytes())?;

    let is_session = |i: &Item| i.root == Root::Local && i.rel.starts_with("sessions/");
    let (sessions, others): (Vec<Item>, Vec<Item>) = items.into_iter().partition(is_session);
    for item in &others {
        out.item(item)?;
    }
    for item in &sessions {
        // (what is in the folders of the sessions comes with them)
        if let Some(id) = id_of(&item.rel) {
            out.session(&roots.local.join("sessions"), id)?;
        }
    }

    let mut report = Report {
        files: out.names.len() - 1,
        ..Report::default()
    };
    let mut keys = BTreeMap::new();
    for id in std::mem::take(&mut out.keys) {
        match vault::export_key(id) {
            Some(key) => {
                keys.insert(vault::hex(&id), vault::hex(&*key));
            }
            None => report.no_key += 1,
        }
    }
    if vault::locked() {
        // NotepadEX was locked meanwhile: the keys are not in it
        return Err(std::io::Error::other(LOCKED));
    }
    let mut passwords = BTreeMap::new();
    if parts.contains(&Part::Passwords) {
        for account in accounts() {
            if let Some(secret) = crate::agent::secrets::read(&account) {
                passwords.insert(account, secret);
            } else if account.starts_with("database-") {
                report.no_password += 1;
            }
        }
    }
    let last = json!({ "keys": keys, "passwords": passwords }).to_string();
    out.bytes(KEYS, last.as_bytes())?;
    let Out { tar, names, .. } = out;
    let file = tar.into_inner()?.finish()?.finish()?;
    let file = file.into_inner().map_err(|e| e.into_error())?;
    file.sync_all()?;
    report.bytes = file.metadata()?.len();
    drop(file);
    check(path, lock, &names, progress)?;
    Ok(report)
}

/// The names of what is in the credential store itself. The link to the
/// cloud is not among them: every device has its own.
fn accounts() -> Vec<String> {
    if crate::agent::secrets::file_only() {
        return Vec::new();
    }
    let mut all = crate::agent::secrets::accounts();
    all.extend(crate::database::saved::accounts());
    all.extend(crate::repl::servers::accounts());
    all.push("github-token-github.com".into());
    all.push("gitlab-token-gitlab.com".into());
    all
}

/// The id of a session, from its JSON file.
fn id_of(rel: &str) -> Option<&str> {
    let id = rel.strip_prefix("sessions/")?.strip_suffix(".json")?;
    nex_session::is_valid_id(id).then_some(id)
}

struct Out<'a> {
    tar: Tar<File>,
    progress: &'a Progress,
    /// The keys that sealed content names.
    keys: BTreeSet<KeyId>,
    names: BTreeSet<String>,
}

impl Out<'_> {
    fn bytes(&mut self, name: &str, bytes: &[u8]) -> io::Result<()> {
        self.stream(name, bytes, bytes.len() as u64, 0o600, 0)
    }

    fn stream(
        &mut self,
        name: &str,
        from: impl Read,
        size: u64,
        mode: u32,
        changed: u64,
    ) -> io::Result<()> {
        let mut header = tar::Header::new_gnu();
        header.set_size(size);
        header.set_mode(mode);
        header.set_mtime(changed);
        let mut scan = Scan {
            from: from.take(size),
            tail: Vec::new(),
            read: 0,
            keys: &mut self.keys,
            progress: self.progress,
        };
        self.tar.append_data(&mut header, name, &mut scan)?;
        if scan.read != size {
            return Err(io::Error::other(format!(
                "{name} was changed while it was read. Try again."
            )));
        }
        self.names.insert(name.to_owned());
        Ok(())
    }

    /// A file that is gone by now is left out.
    fn item(&mut self, item: &Item) -> io::Result<()> {
        match File::open(&item.path) {
            Ok(file) => self.file(&item.name(), file),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(named(e, &item.path)),
        }
    }

    fn file(&mut self, name: &str, mut file: File) -> io::Result<()> {
        let meta = file.metadata()?;
        let changed = (meta.modified().ok())
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map_or(0, |d| d.as_secs());
        #[cfg(unix)]
        let mode = std::os::unix::fs::PermissionsExt::mode(&meta.permissions()) & 0o777;
        #[cfg(not(unix))]
        let mode = 0o600;
        if meta.len() > SMALL {
            return self.stream(name, file, meta.len(), mode, changed);
        }
        let mut bytes = Vec::new();
        file.read_to_end(&mut bytes)?;
        if name.starts_with("local/keys/") {
            self.keys.extend(key_of_password(&bytes));
        }
        self.stream(name, &bytes[..], bytes.len() as u64, mode, changed)
    }

    /// A session and its texts. Its window may store it again at any moment:
    /// the files of an older state are then deleted, so all are opened
    /// before one is read.
    fn session(&mut self, dir: &Path, id: &str) -> io::Result<()> {
        for _ in 0..50 {
            let Ok(json) = std::fs::read(dir.join(format!("{id}.json"))) else {
                return Ok(());
            };
            let mut texts = Vec::new();
            for e in std::fs::read_dir(dir.join(id))
                .into_iter()
                .flatten()
                .flatten()
            {
                let Ok(name) = e.file_name().into_string() else {
                    continue;
                };
                let rel = format!("sessions/{id}/{name}");
                if part_of(Root::Local, &rel).is_none() || clean_rel(&rel).is_none() {
                    continue;
                }
                if let Ok(file) = File::open(e.path()) {
                    texts.push((name, file));
                }
            }
            let v: Value = serde_json::from_slice(&json).unwrap_or_default();
            let there = |f: &str| {
                let is_it = |n: &str| n.split_once('.').is_some_and(|(n, _)| n == f);
                texts.iter().any(|(n, _)| is_it(n))
            };
            let tabs = v["tabs"].as_array().into_iter().flatten();
            let missing = tabs
                .filter_map(|t| t["text_file"].as_str())
                .any(|f| !there(f));
            let still = std::fs::read(dir.join(format!("{id}.json"))).ok();
            // (a text that is missing for good is no reason to give up)
            if missing && still.as_deref() != Some(&json[..]) {
                std::thread::sleep(Duration::from_millis(20));
                continue;
            }
            for (name, file) in texts {
                self.file(&format!("local/sessions/{id}/{name}"), file)?;
            }
            return self.bytes(&format!("local/sessions/{id}.json"), &json);
        }
        Err(io::Error::other(
            "A session changed all the time. Try again.",
        ))
    }
}

fn named(e: io::Error, path: &Path) -> io::Error {
    io::Error::new(e.kind(), format!("{}: {e}", path.display()))
}

/// The key that a file of [`crate::passwords`] names.
fn key_of_password(note: &[u8]) -> Option<KeyId> {
    use base64::engine::general_purpose::STANDARD;
    use base64::Engine;
    let text = std::str::from_utf8(note).ok()?.trim();
    let sealed = STANDARD.decode(text.strip_prefix("sealed ")?.trim()).ok()?;
    seal::key_id(&sealed)
}

/// Reads on, and notes the keys of the sealed content that comes by.
struct Scan<'a, R> {
    from: R,
    /// The end of what was read: a head may go on in what comes next.
    tail: Vec<u8>,
    read: u64,
    keys: &'a mut BTreeSet<KeyId>,
    progress: &'a Progress,
}

impl<R: Read> Read for Scan<'_, R> {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        let n = self.from.read(out)?;
        self.read += n as u64;
        self.progress.add(n as u64)?;
        self.tail.extend_from_slice(&out[..n]);
        for at in memchr::memmem::find_iter(&self.tail, seal::MAGIC) {
            // content with a key of its own has the id "thisfile", and that
            // key is before it, sealed
            let id = seal::key_id(&self.tail[at..]).filter(|id| id != b"thisfile");
            self.keys.extend(id);
        }
        let keep = self.tail.len().min(seal::HEAD - 1);
        self.tail.drain(..self.tail.len() - keep);
        Ok(n)
    }
}

// ----- reading --------------------------------------------------------------

pub type Source = flate2::read::GzDecoder<age::Reader<BufReader<File>>>;

pub fn open(path: &Path, password: &str) -> io::Result<tar::Archive<Source>> {
    open_with(path, Lock::Password(password))
}

fn open_with(path: &Path, lock: Lock<'_>) -> io::Result<tar::Archive<Source>> {
    let file = BufReader::with_capacity(1 << 17, File::open(path)?);
    let file = match lock {
        Lock::Password(password) => age::Reader::new(file, password),
        Lock::Kept(sealer) => age::Reader::of(file, sealer),
    };
    let file = file.map_err(|e| {
        let inner = e.get_ref().and_then(|e| e.downcast_ref::<age::Error>());
        match inner {
            Some(age::Error::Damaged("not an age file") | age::Error::NotPassword) => {
                io::Error::other(NO_BACKUP)
            }
            _ => e,
        }
    })?;
    Ok(tar::Archive::new(flate2::read::GzDecoder::new(file)))
}

/// What the backup says about itself: its first entry.
pub fn manifest(path: &Path, password: &str) -> Result<Manifest, String> {
    let mut tar = open(path, password).map_err(|e| e.to_string())?;
    let mut entries = tar.entries().map_err(|e| e.to_string())?;
    let first = entries.next().and_then(Result::ok);
    read_manifest(first)
}

pub fn read_manifest(first: Option<tar::Entry<'_, Source>>) -> Result<Manifest, String> {
    let first = first.filter(|e| *e.path_bytes() == *MANIFEST.as_bytes());
    let mut text = String::new();
    first
        .and_then(|e| e.take(1 << 20).read_to_string(&mut text).ok())
        .ok_or(NO_BACKUP)?;
    Manifest::parse(&text)
}

/// Reads to the very end, which tells whether the file is whole.
pub fn drain(tar: tar::Archive<Source>) -> io::Result<()> {
    let mut gz = tar.into_inner();
    io::copy(&mut gz, &mut io::sink())?;
    io::copy(&mut gz.into_inner(), &mut io::sink())?;
    Ok(())
}

/// A backup is only one when it can be read.
fn check(
    path: &Path,
    lock: Lock<'_>,
    names: &BTreeSet<String>,
    progress: &Progress,
) -> io::Result<()> {
    let bad = |why: String| io::Error::other(format!("The backup could not be read back: {why}"));
    let read = || -> io::Result<BTreeSet<String>> {
        let mut tar = open_with(path, lock)?;
        let mut found = BTreeSet::new();
        for entry in tar.entries()? {
            let mut entry = entry?;
            let name = String::from_utf8_lossy(&entry.path_bytes()).into_owned();
            let mut buffer = vec![0; 1 << 16];
            loop {
                let n = entry.read(&mut buffer)?;
                progress.add(n as u64)?;
                if n == 0 {
                    break;
                }
            }
            found.insert(name);
        }
        drain(tar)?;
        Ok(found)
    };
    match read() {
        Ok(found) if found == *names => Ok(()),
        Ok(_) => Err(bad("files are missing.".into())),
        Err(e) if e.to_string() == CANCELLED => Err(e),
        Err(e) => Err(bad(e.to_string())),
    }
}
