//! Which Notepad++ plugins are limited to some files and sites, and what
//! NotepadEX does for one that is.
//!
//! A limited plugin runs in a process of its own ([`super::apart`]) inside
//! the fence of File > Program Access (crate nex-fence): it opens the
//! folders of the workspace, the plugins' own folders and the system. The
//! system keeps it to that. But NotepadEX itself opens every file, and
//! Notepad++ has messages to open and save files by name. So a question of
//! a limited plugin is looked at first ([`files`]), and the user is asked
//! about a file the plugin could not open itself.
//!
//! A plugin is limited when it is new: one that was there before keeps to
//! what it could do ([`meet`]). So does one that is known to need more
//! ([`NEEDS_MORE`]).
//!
//! This is no wall for a plugin that means harm: it has the text of the
//! open documents, and it can press the keys and choose the menus of
//! NotepadEX as the user can.

#[cfg(any(windows, test))]
use super::msgs::*;
#[cfg(any(windows, test))]
use super::wire::{ask, Reader};
use nex_fence::{key, Folder, Kind, Settings};
use std::collections::BTreeSet;
use std::path::{Component, Path, PathBuf};

/// Plugins (by the name of their DLL) that do little without the user's
/// other files or programs.
const NEEDS_MORE: &[&str] = &[
    // they run programs or scripts of the user's
    "ActiveX",
    "AndroidLogger",
    "BlitzSearch",
    "CSScriptNpp",
    "exec++",
    "GitSCM",
    "JavaExecutor",
    "jN",
    "Linter",
    "Linter++",
    "LuaScript",
    "MZC8051",
    "NPPFSIPlugin",
    "NppEventExec",
    "NppExec",
    "NppFormatter",
    "NppGTags",
    "NppJavaPlugin",
    "NppMenuScripts",
    "nppplugin_svn",
    "NppSaveAsAdmin",
    "NppScripts",
    "NWScript-Npp",
    "pork2sausage",
    "pycalc",
    "PythonScript",
    "rdmd-en-x64",
    "rdmd-ja-x64",
    "RunMe",
    "rustnpp",
    "selectNLaunch",
    "WakaTime",
    // they look through folders, or open files of any
    "BatPathIntelliSense",
    "BigFiles",
    "ComparePlus",
    "CompressedFileViewer",
    "DocxReader",
    "DraftSync",
    "Explorer",
    "FileFinder",
    "HugeFiles",
    "MultiReplace",
    "NppGZipFileViewer",
    "NppMultiSearch",
    "nppplugin_ofis2",
    "NppPluginOpenHost",
    "NppRegExTractorPlugin",
    "OpenSelection",
    "SessionMgr",
    "SourceCookifier",
    "TagLEET",
    "TCSyslogFinder",
    // they change NotepadEX's settings
    "CollectionInterface",
    "NoRemoteReopen",
];

/// The names of the plugins that were loaded before, one in a line.
const MET: &str = ".notepadex-met";

/// What a plugin is called in File > Program Access.
pub fn id(dll: &Path) -> String {
    let stem = dll.file_stem().unwrap_or_default();
    stem.to_string_lossy().into_owned()
}

/// Whether the user wants the plugin limited. It counts for one in a
/// process of its own, from its next start on.
pub fn wanted(s: &Settings, dll: &Path) -> bool {
    s.fences(Kind::Plugin, &id(dll))
}

/// The plugins met before; `None` when no version that limits plugins ran
/// yet.
pub fn met(root: &Path) -> Option<BTreeSet<String>> {
    let text = std::fs::read_to_string(root.join(MET)).ok()?;
    Some(text.lines().map(str::to_string).collect())
}

pub fn store_met(root: &Path, met: &BTreeSet<String>) -> std::io::Result<()> {
    std::fs::create_dir_all(root)?;
    let lines: Vec<&str> = met.iter().map(String::as_str).collect();
    std::fs::write(root.join(MET), lines.join("\n"))
}

/// What meeting the plugins `dlls` gives.
#[derive(Debug, Default, PartialEq)]
pub struct Meeting {
    pub met: BTreeSet<String>,
    /// New ones that go outside the fence ([`Settings::outside`]).
    pub outside: Vec<String>,
    /// New ones that are limited from now on.
    pub limited: Vec<String>,
}

/// Decides about plugins that are new. `can`: plugins can be limited on
/// this computer now. One that worked without limits does not get them
/// because that changes later.
pub fn meet(
    before: Option<&BTreeSet<String>>,
    dlls: &[PathBuf],
    s: &Settings,
    can: bool,
    apart: impl Fn(&Path) -> bool,
) -> Meeting {
    let mut out = Meeting {
        met: before.cloned().unwrap_or_default(),
        ..Default::default()
    };
    for dll in dlls {
        let id = id(dll);
        if !out.met.insert(id.clone()) || !s.fences(Kind::Plugin, &id) {
            continue;
        }
        let more = NEEDS_MORE.iter().any(|n| n.eq_ignore_ascii_case(&id));
        if before.is_some() && can && !more && apart(dll) {
            out.limited.push(id);
        } else {
            out.outside.push(key(Kind::Plugin, &id));
        }
    }
    out
}

/// A file that a question has NotepadEX open or save.
#[derive(Debug, PartialEq)]
#[cfg_attr(not(any(windows, test)), allow(dead_code))]
pub struct Wish {
    pub path: String,
    pub write: bool,
    /// It is a session: the files in it are opened too.
    pub session: bool,
}

/// The file that `question` ([`ask`]) names, if NotepadEX would open or save
/// one because of it. A document that is open already is none.
#[cfg(any(windows, test))]
pub fn files(question: &[u8]) -> Option<Wish> {
    let mut r = Reader(question);
    let wish = |path, write, session| {
        Some(Wish {
            path,
            write,
            session,
        })
    };
    match r.number()? {
        ask::NPP => {
            let msg = r.number()? as u32;
            let (write, session) = match msg {
                NPPM_DOOPEN => (false, false),
                NPPM_LOADSESSION => (false, true),
                NPPM_SAVECURRENTFILEAS | NPPM_SAVECURRENTSESSION => (true, false),
                _ => return None,
            };
            let packed = r.bytes()?;
            let mut r = Reader(packed);
            // wParam, and whether there is a name
            let (_, there) = (r.number()?, r.number()?);
            if there == 0 {
                return None;
            }
            // as it is read when the question is answered
            let units: Vec<u16> = (r.bytes()?.chunks_exact(2))
                .map(|b| u16::from_ne_bytes([b[0], b[1]]))
                .take_while(|c| *c != 0)
                .collect();
            wish(String::from_utf16_lossy(&units), write, session)
        }
        ask::SESSION_FILES => wish(r.text()?, false, false),
        ask::SAVE_SESSION => wish(r.text()?, true, false),
        _ => None,
    }
}

/// Whether `path` may be on a network server (or a device). Only to look at
/// it would tell the server who the user is.
#[cfg_attr(not(any(windows, test)), allow(dead_code))]
pub fn on_network(path: &str) -> bool {
    cfg!(windows) && path.starts_with(['\\', '/'])
}

/// Whether `path` is written as one in `folder`.
fn written_in(path: &Path, folder: &Path) -> bool {
    let parts = |p: &Path| -> Vec<String> {
        let parts = p.components();
        parts
            .map(|c| c.as_os_str().to_string_lossy().to_lowercase())
            .collect()
    };
    !path.components().any(|c| c == Component::ParentDir) && parts(path).starts_with(&parts(folder))
}

/// `path` with nothing in it that leads elsewhere, `None` when that cannot
/// be said.
fn plain(path: &Path) -> Option<PathBuf> {
    if !path.is_absolute() {
        return None;
    }
    if let Ok(p) = std::fs::canonicalize(path) {
        return Some(p);
    }
    // a file that is made: its folder is there
    let name = match path.components().next_back()? {
        Component::Normal(n) => n,
        _ => return None,
    };
    // (a link that leads nowhere yet)
    if std::fs::symlink_metadata(path).is_ok() {
        return None;
    }
    Some(std::fs::canonicalize(path.parent()?).ok()?.join(name))
}

/// Whether `path` is in one of `folders`, for changing it when `write`.
#[cfg_attr(not(any(windows, test)), allow(dead_code))]
pub fn covered(folders: &[Folder], path: &Path, write: bool) -> bool {
    // (the server of one of the folders is known already)
    if on_network(&path.to_string_lossy()) && !folders.iter().any(|f| written_in(path, &f.path)) {
        return false;
    }
    let Some(path) = plain(path) else {
        return false;
    };
    let real = |f: &Folder| std::fs::canonicalize(&f.path).ok();
    // the deepest folder says it, as in the fence
    let of = folders
        .iter()
        .filter_map(|f| Some((real(f)?, f.write)))
        .filter(|(f, _)| path.starts_with(f))
        .max_by_key(|(f, w)| (f.components().count(), *w));
    of.is_some_and(|(_, w)| w || !write)
}

#[cfg(test)]
mod tests {
    use super::super::wire::Writer;
    use super::*;

    fn names(l: &[&str]) -> BTreeSet<String> {
        l.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn plugins_that_were_there_stay_as_they_are() {
        let mut s = Settings::default();
        s.fenced.insert(Kind::Plugin);
        let dlls: Vec<PathBuf> = ["Old", "nppexec", "New", "HexEditor"]
            .iter()
            .map(|n| Path::new("plugins").join(n).join(format!("{n}.dll")))
            .collect();
        let apart = |d: &Path| !d.ends_with("HexEditor.dll");
        // the first start of a version that has limits
        let first = meet(None, &dlls, &s, true, apart);
        assert_eq!(first.outside.len(), 4);
        assert!(first.limited.is_empty());
        assert!(meet(Some(&first.met), &dlls, &s, true, apart)
            .outside
            .is_empty());
        // later ones
        let old = names(&["Old"]);
        let m = meet(Some(&old), &dlls, &s, true, apart);
        assert_eq!(m.limited, ["New"]);
        assert_eq!(m.outside, ["plugins:nppexec", "plugins:HexEditor"]);
        // Windows has no account for them yet: they are used to that then
        let m = meet(Some(&old), &dlls, &s, false, apart);
        assert!(m.limited.is_empty() && m.outside.len() == 3);
        // plugins are not limited at all, by the user's choice
        s.fenced.clear();
        let m = meet(Some(&old), &dlls, &s, true, apart);
        assert!(m.limited.is_empty() && m.outside.is_empty());
    }

    #[test]
    fn met_plugins_are_kept() {
        let root = std::env::temp_dir().join(format!("nex-met-{}", std::process::id()));
        assert_eq!(met(&root), None);
        store_met(&root, &names(&[])).unwrap();
        assert_eq!(met(&root), Some(names(&[])));
        store_met(&root, &names(&["A b", "C"])).unwrap();
        assert_eq!(met(&root), Some(names(&["A b", "C"])));
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn files_in_questions() {
        let npp = |msg: u32, path: &str| {
            let wide: Vec<u16> = path.encode_utf16().chain([0]).collect();
            // SAFETY: what these messages expect.
            let packed = unsafe {
                super::super::wire::pack(false, msg, 0, wide.as_ptr() as isize, &mut |_, _| 0)
            };
            let q = Writer::default().number(ask::NPP).number(msg as isize);
            files(&q.bytes(&packed.unwrap()).0).map(|w| (w.path, w.write, w.session))
        };
        let path = r"C:\é\a.txt";
        let of = |write, session| Some((path.to_string(), write, session));
        assert_eq!(npp(NPPM_DOOPEN, path), of(false, false));
        assert_eq!(npp(NPPM_LOADSESSION, path), of(false, true));
        assert_eq!(npp(NPPM_SAVECURRENTFILEAS, path), of(true, false));
        assert_eq!(npp(NPPM_SAVECURRENTSESSION, path), of(true, false));
        assert_eq!(npp(NPPM_SETSTATUSBAR, path), None);
        let q = |kind| files(&Writer::default().number(kind).text(path).0).map(|w| w.write);
        assert_eq!(q(ask::SESSION_FILES), Some(false));
        assert_eq!(q(ask::SAVE_SESSION), Some(true));
        assert_eq!(files(&[1, 2]), None);
    }

    #[test]
    fn files_in_folders() {
        let base = std::env::temp_dir().join(format!("nex-covered-{}", std::process::id()));
        for d in ["plugins/Config", "work", "other"] {
            std::fs::create_dir_all(base.join(d)).unwrap();
        }
        std::fs::write(base.join("other/a.txt"), "").unwrap();
        let folder = |p: &str, write| Folder {
            path: base.join(p),
            write,
        };
        let all = [
            folder("plugins", false),
            folder("plugins/Config", true),
            folder("work", true),
        ];
        let ok = |p: &str, write| covered(&all, &base.join(p), write);
        assert!(ok("work/new.txt", true) && ok("plugins/Config/a.ini", true));
        assert!(ok("plugins/x.txt", false) && !ok("plugins/x.txt", true));
        assert!(!ok("other/a.txt", false) && !ok("work/../other/a.txt", false));
        assert!(!ok("work/none/../../other/new.txt", true));
        assert!(!covered(&all, Path::new("work/new.txt"), false));
        assert!(written_in(Path::new("/Srv/a/b"), Path::new("/srv/a")));
        assert!(!written_in(Path::new("/srv/ab"), Path::new("/srv/a")));
        assert!(!written_in(Path::new("/srv/a/../b"), Path::new("/srv/a")));
        #[cfg(unix)]
        {
            use std::os::unix::fs::symlink;
            symlink(base.join("other"), base.join("work/link")).unwrap();
            symlink(base.join("other/later"), base.join("work/later")).unwrap();
            assert!(!ok("work/link/a.txt", false) && !ok("work/later", true));
        }
        std::fs::remove_dir_all(&base).unwrap();
    }
}
