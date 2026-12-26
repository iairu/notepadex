//! What exactly is installed, what an update changes, and the way back.
//!
//! * **Receipts** (`receipts.json`): for each extension the SHA-256 of the
//!   archive it came as and of every file, when and from where. The
//!   checksums of versions that were installed once stay known, also after
//!   an uninstall: the registry has none to compare with, so a version that
//!   is suddenly another file is noticed by the one seen before.
//! * **Review** ([`Store::prepare`]): an update is unpacked beside the
//!   installed extensions and compared with what is there. Nothing changes
//!   until [`Store::apply`], which puts in place only the files that were
//!   compared.
//! * **The way back**: an update moves the replaced version to `previous/`,
//!   and [`Store::go_back`] swaps the two.

use crate::manifest::Manifest;
use crate::store::{check_id, Extension, Store};
use nex_core::fs;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

/// Files by their path in the extension, with `/` on every system.
type Tree = BTreeMap<String, Vec<u8>>;

/// The longest text whose changes are shown line by line.
const MAX_TEXT: usize = 1024 * 1024;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Source {
    Registry,
    /// A folder on this computer.
    Folder,
    /// Installed before there were receipts.
    #[default]
    #[serde(other)]
    Unknown,
}

/// What was installed.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Receipt {
    pub version: String,
    #[serde(default)]
    pub source: Source,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub dev: bool,
    /// The SHA-256 of the downloaded archive.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub archive: Option<String>,
    /// Seconds since 1970 (UTC).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub installed: Option<u64>,
    /// The SHA-256 of every file.
    #[serde(default)]
    pub files: BTreeMap<String, String>,
}

/// `receipts.json`, by extension id.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Receipts {
    #[serde(default)]
    installed: BTreeMap<String, Receipt>,
    #[serde(default)]
    previous: BTreeMap<String, Receipt>,
    /// The archives seen so far: version to SHA-256.
    #[serde(default)]
    seen: BTreeMap<String, BTreeMap<String, String>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileKind {
    Added,
    Removed,
    Changed,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileChange {
    pub path: String,
    pub kind: FileKind,
    /// Bytes before and after.
    pub sizes: (usize, usize),
    /// The text before and after; none for other files and long ones.
    pub text: Option<(String, String)>,
}

/// What an update, or going back, changes.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Changes {
    pub id: String,
    pub name: String,
    pub repository: Option<String>,
    /// The installed version; none when nothing is installed.
    pub from: Option<String>,
    pub to: String,
    /// The SHA-256 of the archive.
    pub archive: Option<String>,
    /// What deserves a second look.
    pub warnings: Vec<String>,
    pub notes: Vec<String>,
    pub files: Vec<FileChange>,
    /// How many files stay as they are.
    pub same: usize,
}

/// An extension that is unpacked, and not installed yet.
#[derive(Debug)]
pub struct Pending {
    pub id: String,
    dir: PathBuf,
    receipt: Receipt,
    /// What to show the user before [`Store::apply`]; none for a first
    /// install with nothing unusual.
    pub review: Option<Changes>,
}

impl Pending {
    /// To be installed as a dev extension, without a look at the changes.
    pub fn dev(mut self) -> Pending {
        self.receipt.dev = true;
        self
    }
}

/// What [`Store::check_files`] found.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Checked {
    pub files: usize,
    /// Files that are not as they were installed: changed, added, missing.
    pub changed: Vec<String>,
}

fn hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

fn hashes(tree: &Tree) -> BTreeMap<String, String> {
    tree.iter().map(|(p, b)| (p.clone(), hex(b))).collect()
}

/// The files in `dir`; links are left out, as no installed extension has
/// any.
fn tree(dir: &Path) -> Result<Tree, String> {
    fn walk(dir: &Path, at: &str, out: &mut Tree) -> std::io::Result<()> {
        for item in fs::list(dir)? {
            let path = format!("{at}{}", item.name);
            if item.link || item.special {
                continue;
            } else if item.dir {
                walk(&item.path, &format!("{path}/"), out)?;
            } else {
                out.insert(path, fs::read(&item.path)?);
            }
        }
        Ok(())
    }
    let mut out = Tree::new();
    walk(dir, "", &mut out).map_err(|e| format!("reading {}: {e}", dir.display()))?;
    Ok(out)
}

// ----- folders, on the disk or in the web app's memory ----------------------

#[cfg(not(target_arch = "wasm32"))]
fn remove(dir: &Path) -> Result<(), String> {
    match std::fs::remove_dir_all(dir) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
            Err(format!("removing {}: {e}", dir.display()))
        }
        _ => Ok(()),
    }
}

#[cfg(target_arch = "wasm32")]
fn remove(dir: &Path) -> Result<(), String> {
    fs::kept(|k| k.remove(dir));
    Ok(())
}

/// Moves a folder to a place where there is none.
#[cfg(not(target_arch = "wasm32"))]
fn move_dir(from: &Path, to: &Path) -> Result<(), String> {
    let moved = to
        .parent()
        .map_or(Ok(()), std::fs::create_dir_all)
        .and_then(|()| std::fs::rename(from, to));
    moved.map_err(|e| format!("moving {} to {}: {e}", from.display(), to.display()))
}

#[cfg(target_arch = "wasm32")]
fn move_dir(from: &Path, to: &Path) -> Result<(), String> {
    let files = tree(from)?;
    remove(from)?;
    fs::kept(|k| {
        for (path, bytes) in files {
            k.put(to.join(path), bytes);
        }
    });
    Ok(())
}

#[cfg(all(not(target_arch = "wasm32"), feature = "net"))]
fn put(path: &Path, bytes: Vec<u8>) -> Result<(), String> {
    path.parent()
        .map_or(Ok(()), std::fs::create_dir_all)
        .and_then(|()| std::fs::write(path, bytes))
        .map_err(|e| format!("writing {}: {e}", path.display()))
}

#[cfg(target_arch = "wasm32")]
fn put(path: &Path, bytes: Vec<u8>) -> Result<(), String> {
    fs::kept(|k| k.put(path.to_path_buf(), bytes));
    Ok(())
}

fn now() -> Option<u64> {
    #[cfg(target_arch = "wasm32")]
    return None;
    #[cfg(not(target_arch = "wasm32"))]
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .ok()
        .map(|d| d.as_secs())
}

impl Store {
    fn receipts_path(&self) -> PathBuf {
        self.root.join("receipts.json")
    }

    pub(crate) fn read_receipts(&self) -> Receipts {
        fs::read(&self.receipts_path())
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default()
    }

    /// Changes `receipts.json`, as it is now: another window may have
    /// written it.
    fn change_receipts(&mut self, edit: impl FnOnce(&mut Receipts)) -> Result<(), String> {
        static WRITING: std::sync::Mutex<()> = std::sync::Mutex::new(());
        let _one = WRITING.lock().unwrap_or_else(|e| e.into_inner());
        let mut receipts = self.read_receipts();
        edit(&mut receipts);
        let text = serde_json::to_string_pretty(&receipts).map_err(|e| e.to_string())?;
        let path = self.receipts_path();
        #[cfg(target_arch = "wasm32")]
        fs::kept(|k| k.put(path, text.into_bytes()));
        #[cfg(not(target_arch = "wasm32"))]
        std::fs::create_dir_all(&self.root)
            .and_then(|()| nex_core::safe_write::write(&path, text))
            .map_err(|e| format!("writing {}: {e}", path.display()))?;
        self.receipts = receipts;
        Ok(())
    }

    fn previous_dir(&self, id: &str) -> PathBuf {
        self.root.join("previous").join(id)
    }

    /// Where the version that is replaced waits while the new one moves in.
    fn aside_dir(&self, id: &str) -> PathBuf {
        self.root.join("previous").join(format!(".{id}.replaced"))
    }

    pub(crate) fn pending_dir(&self, id: &str) -> PathBuf {
        self.root.join("pending").join(id)
    }

    /// The manifests of the versions there is a way back to.
    pub(crate) fn read_previous(&self) -> BTreeMap<String, Manifest> {
        (fs::list(&self.root.join("previous")).unwrap_or_default())
            .into_iter()
            .filter(|e| e.dir && check_id(&e.name).is_ok())
            .filter_map(|e| Some((e.name, Manifest::load(&e.path).ok()?)))
            .collect()
    }

    /// The receipt of an installed extension; none when it was installed
    /// before there were receipts, or put there by hand.
    pub fn receipt(&self, id: &str) -> Option<&Receipt> {
        let version = &self.get(id).filter(|e| !e.builtin)?.manifest.version;
        let receipt = self.receipts.installed.get(id)?;
        (receipt.version == *version).then_some(receipt)
    }

    fn previous_receipt(&self, id: &str) -> Option<&Receipt> {
        let version = &self.previous.get(id)?.version;
        let receipt = self.receipts.previous.get(id)?;
        (receipt.version == *version).then_some(receipt)
    }

    /// Looks whether the files of an extension are still those that were
    /// installed; none without a receipt.
    pub fn check_files(&self, id: &str) -> Option<Result<Checked, String>> {
        let receipt = self.receipt(id)?;
        let now = match tree(&self.installed_dir().join(id)) {
            Ok(tree) => hashes(&tree),
            Err(e) => return Some(Err(e)),
        };
        Some(Ok(Checked {
            files: receipt.files.len(),
            changed: differing(&receipt.files, &now),
        }))
    }

    /// Unpacks a downloaded archive beside the installed extensions, and
    /// compares it with what is installed. `wanted` is the id that was
    /// asked for.
    #[cfg(any(feature = "net", target_arch = "wasm32"))]
    pub fn prepare(&self, wanted: Option<&str>, archive: &[u8]) -> Result<Pending, String> {
        let name = wanted.unwrap_or("unpacked");
        check_id(name)?;
        let mut dir = self.pending_dir(name);
        let files = crate::archive::files(archive)?;
        remove(&dir)?;
        let unpacked = files
            .into_iter()
            .try_for_each(|(path, bytes)| put(&dir.join(path), bytes))
            .and_then(|()| Manifest::load(&dir).map_err(|e| e.to_string()))
            .and_then(|m| {
                check_id(&m.id)?;
                match wanted {
                    Some(w) if w != m.id => Err(format!(
                        "the registry sent another extension (\"{}\") than \"{w}\"",
                        m.id
                    )),
                    _ => Ok(m),
                }
            });
        let manifest = match unpacked {
            Ok(m) => m,
            Err(e) => {
                let _ = remove(&dir);
                return Err(e);
            }
        };
        let id = manifest.id;
        if wanted.is_none() {
            let to = self.pending_dir(&id);
            remove(&to)?;
            move_dir(&dir, &to)?;
            dir = to;
        }
        let new = tree(&dir)?;
        let receipt = Receipt {
            version: manifest.version,
            source: match wanted {
                Some(_) => Source::Registry,
                None => Source::Folder,
            },
            dev: false,
            archive: Some(hex(archive)),
            installed: now(),
            files: hashes(&new),
        };
        let review = self.review(&id, &dir, &new, &receipt);
        if review.is_err() {
            let _ = remove(&dir);
        }
        Ok(Pending {
            review: review?,
            id,
            dir,
            receipt,
        })
    }

    /// What the user has to look at before `new` is installed.
    #[cfg(any(feature = "net", target_arch = "wasm32"))]
    fn review(
        &self,
        id: &str,
        dir: &Path,
        new: &Tree,
        receipt: &Receipt,
    ) -> Result<Option<Changes>, String> {
        let seen = (self.receipts.seen.get(id))
            .and_then(|v| v.get(&receipt.version))
            .filter(|sha| Some(*sha) != receipt.archive.as_ref());
        let old = self.get(id);
        if old.is_none() && seen.is_none() {
            return Ok(None);
        }
        let old_tree = match old {
            Some(e) if !e.builtin => tree(&e.dir)?,
            _ => Tree::new(),
        };
        if old_tree == *new {
            return Err(format!(
                "v{} is installed already, and is the newest version that works with this NotepadEX",
                receipt.version
            ));
        }
        let mut changes = compare(old, &old_tree, &Extension::load(dir)?, new);
        changes.archive = receipt.archive.clone();
        if let Some(sha) = seen {
            changes.warnings.insert(
                0,
                format!(
                    "This is not the same file as the v{} that was installed here before \
                     (its SHA-256 was {sha}). A published version should never change.",
                    receipt.version
                ),
            );
        }
        if let Some(e) = old.filter(|e| e.dev) {
            changes.warnings.push(format!(
                "This replaces the copy of v{} you installed from a folder.",
                e.manifest.version
            ));
        }
        if old.is_some_and(|e| e.builtin) {
            changes.notes.push(
                "This takes the place of the copy that comes with NotepadEX. Uninstall brings that one back."
                    .into(),
            );
        }
        if let Some(was) = self.receipt(id).filter(|r| !r.dev) {
            let edited = differing(&was.files, &hashes(&old_tree));
            if !edited.is_empty() {
                changes.warnings.push(format!(
                    "These installed files were changed since they were installed, and are replaced: {}",
                    some(&edited)
                ));
            }
        }
        Ok(Some(changes))
    }

    /// Installs what [`Store::prepare`] unpacked. Returns whether the
    /// version it replaces was kept to go back to.
    pub fn apply(&mut self, pending: Pending) -> Result<bool, String> {
        let now = tree(&pending.dir).map(|t| hashes(&t));
        if now.as_ref() != Ok(&pending.receipt.files) {
            let _ = remove(&pending.dir);
            return Err("the downloaded files were changed meanwhile. Download it again".into());
        }
        self.put_in_place(&pending.id, &pending.dir, pending.receipt)
    }

    /// Throws away what [`Store::prepare`] unpacked.
    pub fn discard(&self, pending: &Pending) {
        let _ = remove(&pending.dir);
    }

    /// Installs the folder `staged`, a copy of `src`'s files made by
    /// [`Store::install_dir`].
    pub(crate) fn put_folder(&mut self, id: &str, staged: &Path, dev: bool) -> Result<(), String> {
        let receipt = Receipt {
            version: Manifest::load(staged).map_err(|e| e.to_string())?.version,
            source: Source::Folder,
            dev,
            archive: None,
            installed: now(),
            files: hashes(&tree(staged)?),
        };
        self.put_in_place(id, staged, receipt).map(|_| ())
    }

    /// Moves the folder `staged` to its place among the installed
    /// extensions, and the version that was there to `previous/`.
    fn put_in_place(&mut self, id: &str, staged: &Path, new: Receipt) -> Result<bool, String> {
        check_id(id)?;
        let (dest, aside) = (self.installed_dir().join(id), self.aside_dir(id));
        remove(&aside)?;
        let mut old = None;
        if fs::is_dir(&dest) {
            // one that works, and is another
            if let Ok(m) = Manifest::load(&dest) {
                let was_dev = self.state.dev.contains(id);
                let files = hashes(&tree(&dest)?);
                if files != new.files && !(was_dev && new.dev) {
                    old = Some(self.receipt_of(id, m.version, files, was_dev));
                }
            }
            move_dir(&dest, &aside)?;
        }
        if let Err(e) = move_dir(staged, &dest) {
            if fs::is_dir(&aside) {
                move_dir(&aside, &dest).map_err(|back| format!("{e}; {back}"))?;
            }
            return Err(e);
        }
        let kept = old.is_some();
        if kept {
            remove(&self.previous_dir(id))?;
            move_dir(&aside, &self.previous_dir(id))?;
        } else {
            remove(&aside)?;
        }
        self.set_dev(id, new.dev)?;
        self.change_receipts(|r| {
            if let Some(old) = old {
                r.previous.insert(id.into(), old);
            }
            if let Some(sha) = &new.archive {
                (r.seen.entry(id.into()).or_default()).insert(new.version.clone(), sha.clone());
            }
            r.installed.insert(id.into(), new);
        })?;
        self.reload();
        Ok(kept)
    }

    /// The receipt of the installed files as they are now.
    fn receipt_of(
        &self,
        id: &str,
        version: String,
        files: BTreeMap<String, String>,
        dev: bool,
    ) -> Receipt {
        let known = (self.receipts.installed.get(id)).filter(|r| r.version == version);
        let mut receipt = known.cloned().unwrap_or_default();
        if receipt.files != files {
            // not what the archive had
            receipt.archive = None;
        }
        Receipt {
            version,
            files,
            dev,
            ..receipt
        }
    }

    fn set_dev(&mut self, id: &str, dev: bool) -> Result<(), String> {
        if dev {
            self.state.dev.insert(id.to_string());
        } else {
            self.state.dev.remove(id);
        }
        self.save_state().map_err(|e| e.to_string())
    }

    /// What going back to the previous version changes.
    pub fn review_back(&self, id: &str) -> Result<Changes, String> {
        let dir = self.previous_dir(id);
        let old = self.get(id).filter(|e| !e.builtin);
        let old_tree = old.map_or(Ok(Tree::new()), |e| tree(&e.dir))?;
        let mut changes = compare(old, &old_tree, &Extension::load(&dir)?, &tree(&dir)?);
        changes.archive = self.previous_receipt(id).and_then(|r| r.archive.clone());
        Ok(changes)
    }

    /// Swaps the installed version and the previous one.
    pub fn go_back(&mut self, id: &str) -> Result<(), String> {
        check_id(id)?;
        let (dest, aside) = (self.installed_dir().join(id), self.aside_dir(id));
        let previous = self.previous_dir(id);
        let back_to = Manifest::load(&previous).map_err(|e| e.to_string())?;
        let files = hashes(&tree(&previous)?);
        let mut receipt = match self.previous_receipt(id) {
            Some(r) if r.files != files => {
                return Err(format!(
                    "the kept files of v{} were changed since: {}",
                    r.version,
                    some(&differing(&r.files, &files))
                ))
            }
            Some(r) => r.clone(),
            None => Receipt {
                version: back_to.version,
                files,
                ..Receipt::default()
            },
        };
        receipt.installed = now();
        let left = Manifest::load(&dest).map_err(|e| e.to_string())?;
        let left_files = hashes(&tree(&dest)?);
        let left = self.receipt_of(id, left.version, left_files, self.state.dev.contains(id));
        remove(&aside)?;
        move_dir(&dest, &aside)?;
        if let Err(e) = move_dir(&previous, &dest) {
            move_dir(&aside, &dest).map_err(|back| format!("{e}; {back}"))?;
            return Err(e);
        }
        move_dir(&aside, &previous)?;
        self.set_dev(id, receipt.dev)?;
        self.change_receipts(|r| {
            r.previous.insert(id.into(), left);
            r.installed.insert(id.into(), receipt);
        })?;
        self.reload();
        Ok(())
    }

    /// Forgets the receipt and the previous version of an extension that is
    /// uninstalled. The checksums of its archives stay known.
    pub(crate) fn forget_versions(&mut self, id: &str) -> Result<(), String> {
        remove(&self.previous_dir(id))?;
        let r = &self.receipts;
        if r.installed.contains_key(id) || r.previous.contains_key(id) {
            self.change_receipts(|r| {
                r.installed.remove(id);
                r.previous.remove(id);
            })?;
        }
        Ok(())
    }

    /// Puts right what a crash in the middle of an update left, and removes
    /// updates that were never answered. Once, as the program starts.
    pub fn tidy(&mut self) {
        let _ = remove(&self.root.join("pending"));
        self.finish_old_installs();
        for item in fs::list(&self.root.join("previous")).unwrap_or_default() {
            let id = (item.name.strip_prefix('.')).and_then(|n| n.strip_suffix(".replaced"));
            let Some(id) = id.filter(|id| check_id(id).is_ok()) else {
                continue;
            };
            let (dest, previous) = (self.installed_dir().join(id), self.previous_dir(id));
            let _ = if !fs::is_dir(&dest) {
                move_dir(&item.path, &dest)
            } else if !fs::is_dir(&previous) {
                move_dir(&item.path, &previous)
            } else {
                remove(&item.path)
            };
        }
    }

    /// Up to 0.6.9 an extension was copied to `installed/.<id>.installing`
    /// and then renamed. Where that failed (on Windows, while another
    /// program read the files), those versions went on using it under this
    /// name, so it has to stay installed.
    fn finish_old_installs(&self) {
        for item in fs::list(&self.installed_dir()).unwrap_or_default() {
            let id = (item.name.strip_prefix('.')).and_then(|n| n.strip_suffix(".installing"));
            let Some(id) = id.filter(|id| item.dir && check_id(id).is_ok()) else {
                continue;
            };
            let dest = self.installed_dir().join(id);
            // beside a version that works, or not readable itself: it stays
            // where it is, and is not shown
            if Manifest::load(&dest).is_ok() || Manifest::load(&item.path).is_err() {
                continue;
            }
            // (what is there was half removed for the new one)
            let _ = remove(&dest).and_then(|()| move_dir(&item.path, &dest));
        }
    }

    /// Puts the files of an archive that the browser kept in place as the
    /// web app starts, as the installed or the `previous` version.
    #[cfg(target_arch = "wasm32")]
    pub fn put_kept(&mut self, archive: &[u8], previous: bool) -> Result<(), String> {
        let staged = self.pending_dir("unpacked");
        remove(&staged)?;
        for (path, bytes) in crate::archive::files(archive)? {
            put(&staged.join(path), bytes)?;
        }
        let manifest = match Manifest::load(&staged) {
            Ok(m) => m,
            Err(e) => {
                remove(&staged)?;
                return Err(e.to_string());
            }
        };
        let id = manifest.id;
        check_id(&id)?;
        let sha = hex(archive);
        let receipt = Receipt {
            version: manifest.version.clone(),
            archive: Some(sha.clone()),
            files: hashes(&tree(&staged)?),
            ..Receipt::default()
        };
        let to = match previous {
            true => self.previous_dir(&id),
            false => self.installed_dir().join(&id),
        };
        remove(&to)?;
        move_dir(&staged, &to)?;
        self.change_receipts(|r| {
            (r.seen.entry(id.clone()).or_default()).insert(manifest.version, sha);
            let list = match previous {
                true => &mut r.previous,
                false => &mut r.installed,
            };
            list.insert(id, receipt);
        })
    }
}

/// The paths whose checksum differs, or that only one side has.
fn differing(a: &BTreeMap<String, String>, b: &BTreeMap<String, String>) -> Vec<String> {
    let paths: BTreeSet<&String> = a.keys().chain(b.keys()).collect();
    paths
        .into_iter()
        .filter(|p| a.get(*p) != b.get(*p))
        .cloned()
        .collect()
}

/// The first of many names.
fn some(names: &[String]) -> String {
    const MOST: usize = 8;
    let mut text = names[..names.len().min(MOST)].join(", ");
    if names.len() > MOST {
        text += &format!(" and {} more", names.len() - MOST);
    }
    text
}

fn compare(old: Option<&Extension>, old_tree: &Tree, new: &Extension, new_tree: &Tree) -> Changes {
    let none = Manifest::default();
    let (was, is) = (old.map_or(&none, |e| &e.manifest), &new.manifest);
    let mut out = Changes {
        id: is.id.clone(),
        name: is.name.clone(),
        repository: is.repository.clone(),
        from: old.map(|e| e.manifest.version.clone()),
        to: is.version.clone(),
        ..Changes::default()
    };
    if old.is_some() {
        if was.name != is.name {
            out.warnings.push(format!(
                "Its name changes from {} to {}.",
                was.name, is.name
            ));
        }
        if was.repository != is.repository {
            let shown = |r: &Option<String>| r.clone().unwrap_or_else(|| "none".into());
            out.warnings.push(format!(
                "Its repository changes from {} to {}.",
                shown(&was.repository),
                shown(&is.repository)
            ));
        }
        if was.authors != is.authors {
            out.warnings.push(format!(
                "Its authors change from {} to {}.",
                was.authors.join(", "),
                is.authors.join(", ")
            ));
        }
    }
    let code = |t: &Tree| t.get("extension.wasm").map(|b| hex(b));
    match (code(old_tree), code(new_tree)) {
        (None, Some(_)) if old.is_some() => out
            .warnings
            .push("It has program code now, which it did not have before.".into()),
        (Some(_), None) => out.notes.push("It has no program code any more.".into()),
        (Some(a), Some(b)) if a != b => out.notes.push("Its program code changes.".into()),
        _ => {}
    }
    let commands = |m: &Manifest| -> BTreeSet<String> {
        (m.exec_capabilities.iter())
            .map(|(command, args)| format!("{command} {}", args.join(" ")).trim().to_string())
            .collect()
    };
    let more: Vec<String> = (commands(is).difference(&commands(was)).cloned()).collect();
    if !more.is_empty() {
        out.warnings
            .push(format!("It declares more programs to run: {}", some(&more)));
    }
    let mut names = |what: &str, a: BTreeSet<String>, b: BTreeSet<String>| {
        for (verb, x, y) in [("Adds", &b, &a), ("Removes", &a, &b)] {
            let list: Vec<String> = x.difference(y).cloned().collect();
            if !list.is_empty() {
                out.notes.push(format!("{verb} {what}: {}", some(&list)));
            }
        }
    };
    let set = |list: &[String]| list.iter().cloned().collect::<BTreeSet<_>>();
    let servers = |m: &Manifest| m.language_servers.keys().cloned().collect();
    names("language servers", servers(was), servers(is));
    let (a, b) = (&was.context_servers, &is.context_servers);
    names("context servers", set(a), set(b));
    names(
        "debug adapters",
        set(&was.debug_adapters),
        set(&is.debug_adapters),
    );
    let (a, b) = (&was.slash_commands, &is.slash_commands);
    names("slash commands", set(a), set(b));
    let of = |f: fn(&Extension) -> Vec<&str>| {
        let set = |e: &Extension| f(e).into_iter().map(str::to_string).collect();
        (old.map(set).unwrap_or_default(), set(new))
    };
    let (a, b) = of(|e| e.languages.iter().map(|l| l.name.as_str()).collect());
    names("languages", a, b);
    let (a, b) = of(|e| {
        let all = e.themes.iter().flat_map(|f| &f.themes);
        all.map(|t| t.name.as_str()).collect()
    });
    names("themes", a, b);
    let (a, b) = of(|e| {
        let all = e.icon_themes.iter().flat_map(|f| &f.themes);
        all.map(|t| t.name.as_str()).collect()
    });
    names("icon themes", a, b);

    let paths: BTreeSet<&String> = old_tree.keys().chain(new_tree.keys()).collect();
    let text = |b: Option<&Vec<u8>>| match b {
        None => Some(String::new()),
        Some(b) if b.len() > MAX_TEXT || b.contains(&0) => None,
        Some(b) => String::from_utf8(b.clone()).ok(),
    };
    for path in paths {
        let (a, b) = (old_tree.get(path), new_tree.get(path));
        if a == b {
            out.same += 1;
            continue;
        }
        out.files.push(FileChange {
            path: path.clone(),
            kind: match (a, b) {
                (None, _) => FileKind::Added,
                (_, None) => FileKind::Removed,
                _ => FileKind::Changed,
            },
            sizes: (a.map_or(0, Vec::len), b.map_or(0, Vec::len)),
            text: text(a).zip(text(b)),
        });
    }
    out
}
