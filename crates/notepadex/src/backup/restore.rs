//! Bringing a backup back.
//!
//! [`prepare`] unpacks it into `restoring` while NotepadEX runs, and makes it
//! fit this computer: paths in the home folder, ids of sessions that are here
//! already, keys and passwords. `plan.json` is written last. [`apply`] moves
//! the files to their places at a start, before anything reads them. Each
//! file is moved on its own, so a start that was cut short goes on with the
//! rest the next time.

use super::archive::{drain, open, read_manifest};
use super::{clean_rel, home, part_of, Manifest, Part, Progress, Root, Roots, KEYS, LOCKED};
use crate::vault;
use serde_json::{json, Value};
use std::collections::BTreeSet;
use std::fs;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::Duration;

const PLAN: &str = "plan.json";
const NEW: &str = "new";
/// Larger settings files are not looked through for paths.
const MAX_TEXT: u64 = 32 << 20;

/// What a restore will bring.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Prepared {
    pub files: usize,
    /// What the user should know.
    pub notes: Vec<String>,
}

// ----- while NotepadEX runs -------------------------------------------------

pub fn prepare(
    roots: &Roots,
    path: &Path,
    password: &str,
    parts: &BTreeSet<Part>,
    progress: &Progress,
) -> Result<Prepared, String> {
    if vault::locked() {
        return Err(LOCKED.into());
    }
    let staging = roots.staging();
    // what an earlier one left
    clear(&staging).map_err(|e| e.to_string())?;
    let prepared = unpack(roots, path, password, parts, progress);
    if prepared.is_err() {
        let _ = clear(&staging);
    }
    prepared.map_err(|e| e.to_string())
}

/// Takes back a restore that waits for the next start.
pub fn forget(roots: &Roots) {
    let _ = fs::remove_file(roots.staging().join(PLAN));
    let _ = clear(&roots.staging());
}

/// Whether a restore waits for the next start.
pub fn is_waiting(roots: &Roots) -> bool {
    roots.staging().join(PLAN).is_file()
}

fn clear(staging: &Path) -> io::Result<()> {
    // first of all it is no plan any more
    let _ = fs::remove_file(staging.join(PLAN));
    match fs::remove_dir_all(staging) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

fn unpack(
    roots: &Roots,
    path: &Path,
    password: &str,
    parts: &BTreeSet<Part>,
    progress: &Progress,
) -> io::Result<Prepared> {
    let new = roots.staging().join(NEW);
    create_private_dir(&new)?;
    // (compressed; it only moves the bar)
    let size = fs::metadata(path)?.len();
    progress.total.store(size * 2, super::Relaxed);

    let mut tar = open(path, password)?;
    let mut entries = tar.entries()?;
    let first = entries.next().transpose()?;
    let manifest = read_manifest(first).map_err(io::Error::other)?;
    let same_system = manifest.os == std::env::consts::OS;
    let mut prepared = Prepared::default();
    let mut last = None;
    let mut dlls = false;
    for entry in entries {
        let mut entry = entry?;
        let name = String::from_utf8_lossy(&entry.path_bytes()).into_owned();
        if name == KEYS {
            let mut text = String::new();
            entry.read_to_string(&mut text)?;
            last = serde_json::from_str::<Value>(&text).ok();
            continue;
        }
        let place = Root::ALL.into_iter().find_map(|root| {
            let rel = name.strip_prefix(root.key())?.strip_prefix('/')?;
            Some((root, clean_rel(rel)?))
        });
        let Some((root, rel)) = place.filter(|_| entry.header().entry_type().is_file()) else {
            continue;
        };
        if !part_of(root, rel).is_some_and(|p| parts.contains(&p)) || roots.of(root).is_none() {
            continue;
        }
        if root == Root::Local && rel.starts_with("plugins/") && !(same_system && cfg!(windows)) {
            dlls = true;
            continue;
        }
        let to = new.join(root.key()).join(rel);
        create_private_dir(to.parent().unwrap_or(&new))?;
        let mut options = fs::OpenOptions::new();
        options.write(true).create(true).truncate(true);
        #[cfg(unix)]
        {
            let program = entry.header().mode().is_ok_and(|m| m & 0o100 != 0);
            let mode = if program { 0o700 } else { 0o600 };
            std::os::unix::fs::OpenOptionsExt::mode(&mut options, mode);
        }
        let mut file = options.open(&to)?;
        let mut buffer = vec![0; 1 << 16];
        loop {
            let n = entry.read(&mut buffer)?;
            progress.add(n as u64)?;
            if n == 0 {
                break;
            }
            io::Write::write_all(&mut file, &buffer[..n])?;
        }
        // the next start puts it in place, also after a power cut
        file.sync_all()?;
        prepared.files += 1;
    }
    drain(tar)?;
    let last = last.ok_or_else(|| io::Error::other("The backup is damaged."))?;
    if dlls {
        prepared.notes.push(
            "Notepad++ plugins were left out: they only run on Windows, and come from a Windows backup."
                .into(),
        );
    }

    let paths = Paths::new(&manifest, roots);
    settings(&new, &paths)?;
    sessions(roots, &new, &paths)?;
    take_keys(&last, parts, &mut prepared);

    let plan = json!({
        "created_ms": crate::session::now_ms(),
        "computer": manifest.computer,
        "notes": prepared.notes,
    });
    nex_core::safe_write::write(roots.staging().join(PLAN), plan.to_string())?;
    Ok(prepared)
}

fn create_private_dir(dir: &Path) -> io::Result<()> {
    let mut b = fs::DirBuilder::new();
    b.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut b, 0o700);
    b.create(dir)
}

/// Keeps the keys and the passwords. Keys are only added to those here.
fn take_keys(last: &Value, parts: &BTreeSet<Part>, prepared: &mut Prepared) {
    let of = |k: &str| last[k].as_object().cloned().unwrap_or_default();
    let mut lost = 0;
    for (id, key) in of("keys") {
        let id = vault::from_hex(&id);
        let key = key.as_str().and_then(nex_core::master::key_from_hex);
        let kept = id
            .zip(key)
            .is_some_and(|(id, key)| vault::import_key(id, key));
        lost += usize::from(!kept);
    }
    if lost > 0 {
        prepared.notes.push(format!(
            "{lost} of the keys to encrypted text could not be kept on this computer. That text stays closed."
        ));
    }
    if !parts.contains(&Part::Passwords) {
        return;
    }
    let mut lost = 0;
    for (account, secret) in of("passwords") {
        let kept = secret
            .as_str()
            .is_some_and(|s| crate::agent::secrets::take_over(&account, s));
        lost += usize::from(!kept);
    }
    if lost > 0 {
        prepared.notes.push(format!(
            "{lost} passwords could not be kept in {}. NotepadEX asks for them again.",
            vault::store_name()
        ));
    }
}

// ----- paths ----------------------------------------------------------------

/// The folders of the other computer, and what they are here.
struct Paths(Vec<(String, String)>);

impl Paths {
    fn new(from: &Manifest, roots: &Roots) -> Paths {
        let text = |p: &Path| p.display().to_string();
        let pairs = [
            (from.local.clone(), text(&roots.local)),
            (from.settings.clone(), text(&roots.settings)),
            (
                from.home.clone(),
                home().map(|h| text(&h)).unwrap_or_default(),
            ),
        ];
        let known = |(a, b): &(String, String)| !a.is_empty() && !b.is_empty();
        Paths(pairs.into_iter().filter(known).collect())
    }

    /// A path of the other computer as it is here; none when it is the same.
    fn map(&self, path: &str) -> Option<String> {
        let (old, new, rest) = self.0.iter().find_map(|(old, new)| {
            let head = path.get(..old.len())?;
            let is_it = match is_windows(old) {
                true => head.eq_ignore_ascii_case(old),
                false => head == old,
            };
            let rest = &path[old.len()..];
            (is_it && (rest.is_empty() || rest.starts_with(['/', '\\'])))
                .then_some((old, new, rest))
        })?;
        let rest = match (is_windows(old), is_windows(new)) {
            (true, false) => rest.replace('\\', "/"),
            (false, true) => rest.replace('/', "\\"),
            _ => rest.to_owned(),
        };
        Some(format!("{new}{rest}")).filter(|n| n != path)
    }

    /// The paths in a settings file. Between Windows and other systems they
    /// stay as they are: where one ends is not known.
    fn map_text(&self, text: &str) -> Option<String> {
        let mut pairs = Vec::new();
        for (old, new) in &self.0 {
            if old == new || is_windows(old) != is_windows(new) {
                continue;
            }
            let mut forms = vec![(old.clone(), new.clone())];
            if is_windows(old) {
                let twice = |s: &str| s.replace('\\', "\\\\");
                let slashes = |s: &str| s.replace('\\', "/");
                forms.push((twice(old), twice(new)));
                forms.push((slashes(old), slashes(new)));
            }
            let xml = |s: &str| s.replace('&', "&amp;").replace('\'', "&apos;");
            for (old, new) in forms {
                pairs.push((xml(&old), xml(&new)));
                pairs.push((old, new));
            }
        }
        let mut out = String::with_capacity(text.len());
        let mut rest = text;
        let mut before = None;
        let mut changed = false;
        while let Some(c) = rest.chars().next() {
            let inside = before.is_some_and(|b: char| b.is_alphanumeric() || "/\\._-".contains(b));
            let found = (!inside).then(|| {
                pairs.iter().find(|(old, _)| {
                    let end = rest.strip_prefix(old.as_str()).map(|r| r.chars().next());
                    end.is_some_and(|c| {
                        c.is_none_or(|c| !(c.is_alphanumeric() || "._- ".contains(c)))
                    })
                })
            });
            if let Some((old, new)) = found.flatten() {
                out.push_str(new);
                rest = &rest[old.len()..];
                before = old.chars().last();
                changed = true;
            } else {
                out.push(c);
                rest = &rest[c.len_utf8()..];
                before = Some(c);
            }
        }
        changed.then_some(out)
    }
}

fn is_windows(path: &str) -> bool {
    path.as_bytes().get(1) == Some(&b':') || path.starts_with("\\\\")
}

/// The settings files name folders: the workspace, recent files, programs.
fn settings(new: &Path, paths: &Paths) -> io::Result<()> {
    let mut files = files_in(&new.join(Root::Settings.key()));
    files.retain(|f| {
        let top = |s: &str| f.starts_with(new.join(Root::Settings.key()).join(s));
        !top("notes") && !top("templates") && !top("scratchpad.md") && !top("agentThreads")
    });
    let local = new.join(Root::Local.key());
    files.extend(["profiles.json", "file_history.txt", "lsp.json"].map(|n| local.join(n)));
    for file in files {
        let is_text = file.extension().and_then(|e| e.to_str());
        if !matches!(is_text, Some("xml" | "json" | "txt" | "ini"))
            || !fs::metadata(&file).is_ok_and(|m| m.len() <= MAX_TEXT)
        {
            continue;
        }
        let Ok(text) = fs::read_to_string(&file) else {
            continue;
        };
        if let Some(text) = paths.map_text(&text) {
            nex_core::safe_write::write_quick(&file, text)?;
        }
    }
    Ok(())
}

fn files_in(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for e in fs::read_dir(dir).into_iter().flatten().flatten() {
        match e.file_type() {
            Ok(t) if t.is_dir() => out.extend(files_in(&e.path())),
            Ok(_) => out.push(e.path()),
            Err(_) => {}
        }
    }
    out.sort();
    out
}

// ----- sessions -------------------------------------------------------------

/// Sessions come beside those that are here. One with the id of another gets
/// a new one; the same one is not brought twice.
fn sessions(roots: &Roots, new: &Path, paths: &Paths) -> io::Result<()> {
    let staged = new.join("local").join("sessions");
    let here = roots.local.join("sessions");
    let now = crate::session::now_ms();
    let mut open = Vec::new();
    for file in fs::read_dir(&staged).into_iter().flatten().flatten() {
        let name = file.file_name().into_string().unwrap_or_default();
        let Some(id) = name
            .strip_suffix(".json")
            .filter(|id| nex_session::is_valid_id(id))
        else {
            continue;
        };
        let json = fs::read(file.path())?;
        let texts = staged.join(id);
        let shells = new.join("local/terminal/sessions").join(&name);
        let taken = here.join(&name).exists() || here.join(id).exists();
        if taken && fs::read(here.join(&name)).is_ok_and(|j| j == json) {
            fs::remove_file(file.path())?;
            let _ = fs::remove_file(shells);
            if texts.exists() {
                fs::remove_dir_all(&texts)?;
            }
            continue;
        }
        let mut path = file.path();
        let mut new_id = id.to_owned();
        if taken {
            new_id = crate::session::new_id();
            let to = staged.join(format!("{new_id}.json"));
            fs::rename(&path, &to)?;
            path = to;
            if texts.exists() {
                fs::rename(&texts, staged.join(&new_id))?;
            }
            if shells.exists() {
                fs::rename(&shells, shells.with_file_name(format!("{new_id}.json")))?;
            }
        }
        // a damaged one is left to the start, which makes do with its texts
        if let Ok(mut v) = serde_json::from_slice::<Value>(&json) {
            fit(&mut v, paths);
            if taken {
                v["id"] = new_id.into();
                // the session it is a copy of goes on in the cloud
                for t in v["tabs"].as_array_mut().into_iter().flatten() {
                    t["sync"] = Value::Null;
                }
            }
            if v["open"] == true {
                open.push((v["updated_ms"].as_u64().unwrap_or(0), path, v));
            } else {
                nex_core::safe_write::write_quick(path, v.to_string())?;
            }
        }
    }
    // the next start continues the newest session that was open: these, not
    // the empty one of a new computer
    open.sort_by_key(|(at, _, _)| *at);
    for (i, (_, path, mut v)) in open.into_iter().enumerate() {
        v["updated_ms"] = (now + AHEAD + i as u64).into();
        nex_core::safe_write::write_quick(path, v.to_string())?;
    }
    Ok(())
}

/// The window that is open now is stored once more, when it closes.
const AHEAD: u64 = 60 * 60 * 1000;

/// The paths in the JSON of a session.
fn fit(v: &mut Value, paths: &Paths) {
    let map = |v: &mut Value| {
        if let Some(new) = v.as_str().and_then(|p| paths.map(p)) {
            *v = new.into();
        }
    };
    for f in v["folders"].as_array_mut().into_iter().flatten() {
        map(f);
    }
    for t in v["tabs"].as_array_mut().into_iter().flatten() {
        if let Some(name) = t.get_mut("name") {
            map(name);
        }
        // a workbook: `book` is where its unsaved changes are
        let part = t["part"]
            .as_str()
            .and_then(|p| serde_json::from_str(p).ok());
        if let Some(mut part) = part.filter(|p: &Value| p["book"].is_string()) {
            map(&mut part["book"]);
            t["part"] = part.to_string().into();
        }
    }
}

// ----- at the start ---------------------------------------------------------

/// What the start brought back, to be told once there is a window.
static DONE: OnceLock<String> = OnceLock::new();

pub fn done() -> Option<&'static str> {
    DONE.get().map(String::as_str)
}

/// Puts a restore that waits in place, unless a NotepadEX is running.
pub fn at_start() {
    let roots = Roots::here();
    if !is_waiting(&roots) {
        return;
    }
    // two starts at once: the second finds it done
    let lock = fs::File::create(roots.local.join("restoring.lock"));
    let Ok(lock) = lock else { return };
    if lock.lock().is_err() {
        return;
    }
    // the one that was closed for this may take a moment
    let store = nex_session::store::Store::at(roots.local.join("sessions"));
    let runs = || store.other_window_running("") || nex_session::instance::is_running(&roots.local);
    for _ in 0..50 {
        if !runs() {
            if let Some(told) = apply(&roots) {
                let _ = DONE.set(told);
            }
            return;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// Moves everything to its place. Returns what to tell the user.
pub fn apply(roots: &Roots) -> Option<String> {
    let staging = roots.staging();
    let plan = fs::read_to_string(staging.join(PLAN)).ok()?;
    let plan: Value = serde_json::from_str(&plan).unwrap_or_default();
    let stamp = plan["created_ms"].as_u64().unwrap_or_default().to_string();
    let aside = roots.replaced().join(stamp);
    let mut failed = Vec::new();
    for root in Root::ALL {
        let from = staging.join(NEW).join(root.key());
        let Some(to) = roots.of(root) else { continue };
        let mut files = files_in(&from);
        // the texts of a session are there before it names them
        files.sort_by_key(|f| (f.parent() == Some(&from.join("sessions")), f.clone()));
        for file in files {
            let Ok(rel) = file.strip_prefix(&from) else {
                continue;
            };
            let old = aside.join(root.key());
            // the old version of a plugin goes as a whole
            let place = match whole(root, rel).filter(|unit| !old.join(unit).exists()) {
                Some(unit) if to.join(&unit).exists() => unit,
                _ => rel.to_path_buf(),
            };
            let moved = match to.join(&place).symlink_metadata() {
                Ok(_) => move_to(&to.join(&place), &old.join(&place)),
                Err(_) => Ok(()),
            };
            if let Err(e) = moved.and_then(|()| move_to(&file, &to.join(rel))) {
                failed.push(format!("{}: {e}", to.join(rel).display()));
            }
        }
    }
    let computer = plan["computer"].as_str().unwrap_or_default();
    let mut told = format!("The backup of \"{computer}\" is restored.");
    if !failed.is_empty() {
        let rest = aside.join("not-restored");
        let kept = fs::create_dir_all(&aside)
            .and_then(|()| fs::rename(staging.join(NEW), &rest))
            .is_ok();
        // they are still there: the next start tries again
        if !kept {
            return Some(format!(
                "Some files of the backup could not be put in place. The next start tries again.\n\n{}",
                failed.join("\n")
            ));
        }
        failed.truncate(10);
        told += &format!(
            "\n\nThese files could not be put in place. They are in \"{}\":\n{}",
            rest.display(),
            failed.join("\n")
        );
    }
    let _ = clear(&staging);
    for note in plan["notes"].as_array().into_iter().flatten() {
        told += &format!("\n\n{}", note.as_str().unwrap_or_default());
    }
    if aside.is_dir() {
        told += &format!(
            "\n\nThe files it replaced are in \"{}\". Delete that folder when you don't need them.",
            aside.display()
        );
    }
    Some(told)
}

/// The folder of the plugin or extension that a file belongs to.
fn whole(root: Root, rel: &Path) -> Option<PathBuf> {
    let mut names = rel.iter();
    let (top, second) = (names.next()?.to_str()?, names.next()?);
    names.next()?;
    let is = matches!(
        (root, top),
        (Root::Extensions, "installed") | (Root::Local, "plugins" | "wasm-plugins")
    );
    is.then(|| Path::new(top).join(second))
}

/// The settings folder in the cloud may be on another drive.
fn move_to(from: &Path, to: &Path) -> io::Result<()> {
    if let Some(dir) = to.parent() {
        fs::create_dir_all(dir)?;
    }
    if fs::rename(from, to).is_ok() {
        return Ok(());
    }
    if from.is_dir() {
        for file in files_in(from) {
            let rel = file.strip_prefix(from).map_err(io::Error::other)?;
            move_to(&file, &to.join(rel))?;
        }
        return fs::remove_dir_all(from);
    }
    fs::copy(from, to)?;
    fs::File::options().write(true).open(to)?.sync_all()?;
    fs::remove_file(from)
}
