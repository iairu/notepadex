//! Settings files that got damaged, or cannot be read for a moment.
//!
//! The files of [`kind_of`] hold what took the user long to set up: the
//! Preferences, the shortcuts and macros, the styles. Of each the program
//! keeps the last state of the last [`KEEP`] days it changed on, in
//! `good-copies` of the settings folder on this computer:
//!
//! ```text
//! good-copies/config.xml/2026-12-24.xml
//! good-copies/config.xml/damaged-1f0c2a77b1d6e853.xml
//! good-copies/profiles/<id>/shortcuts.xml/2026-12-24.xml
//! good-copies/cloud-<hash>/...            of a folder of Cloud & Link
//! ```
//!
//! * A file that is damaged is put aside there, and the newest copy takes
//!   its place. Without a copy the defaults apply.
//! * A file that is there but cannot be read (another program holds it, a
//!   network drive is away) is left alone: the newest copy applies, and
//!   nothing is written over the file until it can be read.
//! * Only text that can be read back is written.
//!
//! `settings.json` is the user's to write. One with a mistake in it is not
//! damaged and stays as it is; only one with bytes that are no text is.
//!
//! The web app keeps its settings in the browser's localStorage and the
//! copies in its IndexedDB: `good_copies/web.rs`.

use std::io;

/// How a settings file is checked.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Kind {
    /// `<NotepadPlus>` with something in it.
    Xml,
    Styles,
    Json,
    /// `settings.json`.
    UserJson,
}

/// None for the files that are read and written as they are.
fn kind_of(name: &str) -> Option<Kind> {
    let file = match name.strip_prefix("profiles/") {
        Some(rest) => rest.split_once('/')?.1,
        None => name,
    };
    Some(match file {
        "config.xml" | "shortcuts.xml" => Kind::Xml,
        "stylers.xml" | "stylersDark.xml" | "themes/DarkModeDefault.xml" => Kind::Styles,
        "profile.json" | "snippets.json" => Kind::Json,
        "settings.json" => Kind::UserJson,
        _ => return None,
    })
}

/// Whether copies of this file are kept.
#[cfg(not(target_arch = "wasm32"))]
pub fn has_copies(name: &str) -> bool {
    kind_of(name).is_some()
}

/// What is wrong with the text of a settings file.
fn check_kind(kind: Kind, text: &str) -> Result<(), String> {
    if text.contains('\0') {
        return Err("it has bytes that are not text".into());
    }
    match kind {
        Kind::UserJson => Ok(()),
        _ if text.trim().is_empty() => Err(crate::native_lang::ui("it is empty").into_owned()),
        Kind::Xml => {
            let doc = roxmltree::Document::parse(text).map_err(|e| e.to_string())?;
            if doc.root_element().has_tag_name("NotepadPlus") {
                Ok(())
            } else {
                Err("the root element is not <NotepadPlus>".into())
            }
        }
        Kind::Styles => nex_syntax::StyleSheet::parse(text).map(|_| ()),
        Kind::Json => match serde_json::from_str::<serde_json::Value>(text) {
            Ok(v) if v.is_object() => Ok(()),
            Ok(_) => Err("it is not an object".into()),
            Err(e) => Err(e.to_string()),
        },
    }
}

/// Whether `text` can be read back as the settings file `name`.
pub fn check(name: &str, text: &str) -> io::Result<()> {
    match kind_of(name) {
        Some(kind) => check_kind(kind, text).map_err(|e| {
            io::Error::new(io::ErrorKind::InvalidData, crate::said!("not written: {e}"))
        }),
        None => Ok(()),
    }
}

/// Characters XML cannot hold, even written as `&#1;`: one of them would
/// make the whole file unreadable.
pub fn fits_xml(c: char) -> bool {
    matches!(c, '\t' | '\n' | '\r' | ' '..='\u{FFFD}' | '\u{10000}'..)
}

#[cfg(not(target_arch = "wasm32"))]
pub use imp::only_read;
#[cfg(target_arch = "wasm32")]
pub use imp::start;
pub use imp::{forget, load, note, read, report, write};

/// [`read`] for the settings file `name` of the profile in use.
pub fn read_config(name: &str) -> Option<String> {
    read(&crate::profiles::resolve(name))
}

/// The days a file is kept of.
const KEEP: usize = 5;

fn today() -> String {
    let (y, m, d) = crate::todo::date::civil(crate::todo::date::today());
    format!("{y:04}-{m:02}-{d:02}")
}

#[cfg(any(test, target_arch = "wasm32"))]
mod web;
#[cfg(target_arch = "wasm32")]
use web::page as imp;

#[cfg(not(target_arch = "wasm32"))]
mod imp {
    use super::*;
    use sha2::{Digest, Sha256};
    use std::collections::HashMap;
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{LazyLock, Mutex, MutexGuard};
    use std::time::Duration;

    /// The damaged files kept of one settings file.
    const KEEP_DAMAGED: usize = 3;
    /// A file that is being written, or that another program holds, is
    /// looked at again this often before it counts as damaged or unreadable.
    const TRIES: u32 = 6;
    const WAIT: Duration = Duration::from_millis(50);

    /// What this process knows of a settings file, by its path.
    #[derive(Default)]
    struct Known {
        /// The text of the newest copy.
        copied: Option<String>,
        /// It could not be read the last time: no waiting for it.
        bad: bool,
    }

    static KNOWN: LazyLock<Mutex<HashMap<PathBuf, Known>>> = LazyLock::new(Mutex::default);
    /// What the window has to say.
    static NOTES: Mutex<Vec<String>> = Mutex::new(Vec::new());
    static ONLY_READ: AtomicBool = AtomicBool::new(false);

    fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
        m.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// This process has no window to tell anything: it changes no file.
    pub fn only_read() {
        ONLY_READ.store(true, Ordering::Relaxed);
    }

    /// Tells the user something about the settings files.
    pub fn note(text: String) {
        let mut notes = lock(&NOTES);
        if !notes.contains(&text) {
            notes.push(text);
        }
    }

    /// Once a frame: shows the notes, after another message was read.
    pub fn report(app: &mut crate::app::App) {
        let mut notes = lock(&NOTES);
        if !notes.is_empty() && !app.dialogs.has_message() {
            let text = std::mem::take(&mut *notes).join("\n\n");
            app.dialogs.message("Settings", text);
        }
    }

    fn hex(bytes: &[u8]) -> String {
        Sha256::digest(bytes)[..8]
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect()
    }

    /// `2026-12-24`, the name of a copy.
    fn is_day(stem: &str) -> bool {
        stem.len() == 10
            && stem.bytes().enumerate().all(|(i, b)| match i {
                4 | 7 => b == b'-',
                _ => b.is_ascii_digit(),
            })
    }

    enum Found {
        Good(String),
        Missing,
        Damaged(Vec<u8>, String),
        Unreadable(io::Error),
    }

    fn look(path: &Path, kind: Kind) -> Found {
        let bytes = match std::fs::read(path) {
            Ok(b) => b,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Found::Missing,
            Err(e) => return Found::Unreadable(e),
        };
        match String::from_utf8(bytes) {
            Ok(text) => match check_kind(kind, &text) {
                Ok(()) => Found::Good(text),
                Err(why) => Found::Damaged(text.into_bytes(), why),
            },
            Err(e) => Found::Damaged(e.into_bytes(), "it has bytes that are not text".into()),
        }
    }

    /// A settings folder and the folder of its copies.
    pub(super) struct Folders {
        pub settings: PathBuf,
        pub copies: PathBuf,
    }

    impl Folders {
        fn of_the_program() -> Folders {
            let settings = crate::app::config_dir();
            let local = crate::app::local_config_dir();
            let mut copies = local.join("good-copies");
            if settings != local {
                let name = hex(settings.as_os_str().as_encoded_bytes());
                copies.push(format!("cloud-{name}"));
            }
            Folders { settings, copies }
        }

        /// The copies of a file, newest first: day and path.
        fn copies(&self, name: &str) -> Vec<(String, PathBuf)> {
            self.find_copies(name).unwrap_or_default()
        }

        /// The same. An error when their folder cannot be read.
        fn find_copies(&self, name: &str) -> io::Result<Vec<(String, PathBuf)>> {
            let mut out: Vec<(String, PathBuf)> = std::fs::read_dir(self.copies.join(name))?
                .flatten()
                .filter_map(|e| {
                    let path = e.path();
                    let day = path.file_stem()?.to_str()?.to_string();
                    is_day(&day).then_some((day, path))
                })
                .collect();
            out.sort();
            out.reverse();
            Ok(out)
        }

        /// The newest copy that can be read: its day and text.
        fn newest(&self, name: &str, kind: Kind) -> Option<(String, String)> {
            self.copies(name)
                .into_iter()
                .find_map(|(day, path)| match look(&path, kind) {
                    Found::Good(text) => Some((day, text)),
                    _ => None,
                })
        }

        /// The same. An error when a copy may be there that cannot be read now.
        /// `made`: their folder is there.
        fn find_newest(
            &self,
            name: &str,
            kind: Kind,
            made: bool,
        ) -> io::Result<Option<(String, String)>> {
            let copies = match self.find_copies(name) {
                Err(e) if e.kind() == io::ErrorKind::NotFound && !made => Vec::new(),
                copies => copies?,
            };
            for (day, path) in copies {
                match look(&path, kind) {
                    Found::Good(text) => return Ok(Some((day, text))),
                    Found::Damaged(..) => {}
                    Found::Missing => return Err(io::ErrorKind::NotFound.into()),
                    Found::Unreadable(e) => return Err(e),
                }
            }
            Ok(None)
        }

        /// A copy of the good `text` of a file, as the one of today.
        fn keep(&self, name: &str, kind: Kind, text: &str) {
            if ONLY_READ.load(Ordering::Relaxed)
                || (kind == Kind::UserJson && !crate::settings_json::is_valid(text))
            {
                return;
            }
            let text = if name.ends_with(crate::config::FILE) {
                crate::config::without_secrets(text)
            } else {
                text.to_string()
            };
            let path = self.settings.join(name);
            let same = |t: &String| *t == text;
            if lock(&KNOWN)
                .get(&path)
                .is_some_and(|k| k.copied.as_ref().is_some_and(same))
            {
                return;
            }
            let today = today();
            let newest = self.newest(name, kind);
            if !newest.is_some_and(|(day, t)| day <= today && t == text) {
                let dir = self.copies.join(name);
                let copy = dir.join(&today).with_extension(extension(name));
                let done = std::fs::create_dir_all(&dir)
                    .and_then(|()| nex_core::safe_write::write_quick(&copy, &text));
                if done.is_err() {
                    return;
                }
                // a day to come: the clock was wrong
                let (later, days): (Vec<_>, Vec<_>) = self
                    .copies(name)
                    .into_iter()
                    .partition(|(day, _)| *day > today);
                for (_, old) in later.into_iter().chain(days.into_iter().skip(KEEP)) {
                    let _ = std::fs::remove_file(old);
                }
            }
            lock(&KNOWN).entry(path).or_default().copied = Some(text);
        }

        /// Puts the content of a damaged file into the folder of its copies.
        /// None: there was nothing in it.
        fn put_aside(&self, name: &str, bytes: &[u8]) -> io::Result<Option<PathBuf>> {
            if bytes.iter().all(|b| *b == 0 || b.is_ascii_whitespace()) {
                return Ok(None);
            }
            let dir = self.copies.join(name);
            std::fs::create_dir_all(&dir)?;
            let to = dir.join(format!("damaged-{}.{}", hex(bytes), extension(name)));
            nex_core::safe_write::write(&to, bytes)?;
            let mut all: Vec<_> = std::fs::read_dir(&dir)?
                .flatten()
                .filter(|e| e.file_name().to_string_lossy().starts_with("damaged-"))
                .filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path())))
                .filter(|(_, p)| *p != to)
                .collect();
            all.sort();
            all.reverse();
            for (_, old) in all.into_iter().skip(KEEP_DAMAGED - 1) {
                let _ = std::fs::remove_file(old);
            }
            Ok(Some(to))
        }

        /// The newest copy takes the place of a damaged file. An error when
        /// the damaged one could not be put aside: it stays then.
        fn repair(
            &self,
            name: &str,
            kind: Kind,
            bytes: &[u8],
            why: &str,
        ) -> io::Result<Option<String>> {
            if ONLY_READ.load(Ordering::Relaxed) {
                return Ok(self.newest(name, kind).map(|(_, text)| text));
            }
            let path = self.settings.join(name);
            let aside = self.put_aside(name, bytes)?;
            // a drive that fails for a moment: not the defaults, nor an older
            // copy, for that
            let mut tries = TRIES;
            let copy = loop {
                tries -= 1;
                match self.find_newest(name, kind, aside.is_some()) {
                    Ok(copy) => break copy,
                    Err(_) if tries > 0 => std::thread::sleep(WAIT),
                    Err(_) => break self.newest(name, kind),
                }
            };
            let mut said = crate::said!("{name} was damaged ({why}).\n");
            match &copy {
                Some((day, text)) => {
                    nex_core::safe_write::write(&path, text)?;
                    said += &format!("NotepadEX restored its copy of {day}.");
                }
                None => {
                    std::fs::remove_file(&path)?;
                    said += "There was no copy of it, so the defaults apply.";
                }
            }
            if let Some(aside) = aside {
                said += &format!("\nThe damaged file is kept as {}", aside.display());
            }
            note(said);
            Ok(copy.map(|(_, text)| text))
        }

        /// The text of a settings file; None when there is none. A damaged
        /// one is repaired. An error: it is there and cannot be read now.
        pub fn load(&self, name: &str, kind: Kind) -> io::Result<Option<String>> {
            let path = self.settings.join(name);
            let was_bad = lock(&KNOWN).get(&path).is_some_and(|k| k.bad);
            let set_bad = |bad| lock(&KNOWN).entry(path.clone()).or_default().bad = bad;
            let mut tries = if was_bad { 1 } else { TRIES };
            loop {
                tries -= 1;
                let error = match look(&path, kind) {
                    Found::Good(text) => {
                        set_bad(false);
                        self.keep(name, kind, &text);
                        return Ok(Some(text));
                    }
                    // the whole folder is away: a drive that is not there
                    Found::Missing if !self.settings.is_dir() && !self.copies(name).is_empty() => {
                        io::Error::new(io::ErrorKind::NotFound, "the settings folder is not there")
                    }
                    Found::Missing => {
                        set_bad(false);
                        return Ok(None);
                    }
                    Found::Damaged(bytes, why) if tries == 0 => {
                        let done = self.repair(name, kind, &bytes, &why);
                        set_bad(done.is_err());
                        return done;
                    }
                    Found::Damaged(_, why) => io::Error::new(io::ErrorKind::InvalidData, why),
                    Found::Unreadable(e) => e,
                };
                if tries == 0 {
                    set_bad(true);
                    if !was_bad {
                        note(format!(
                            "{name} can't be read now: {error}\nNotepadEX goes on with its newest \
                             copy, if there is one, and leaves the file as it is."
                        ));
                    }
                    return Err(error);
                }
                std::thread::sleep(WAIT);
            }
        }

        /// The text of a settings file, or its newest copy while the file
        /// cannot be read.
        pub fn read(&self, name: &str, kind: Kind) -> Option<String> {
            self.load(name, kind)
                .unwrap_or_else(|_| self.newest(name, kind).map(|(_, text)| text))
        }

        /// Writes a settings file with `put`, unless what is there cannot be
        /// read or `text` could not be.
        pub fn write(
            &self,
            name: &str,
            kind: Kind,
            text: &str,
            put: impl FnOnce() -> io::Result<()>,
        ) -> io::Result<()> {
            self.load(name, kind)?;
            put()?;
            self.keep(name, kind, text);
            Ok(())
        }

        pub fn forget(&self, name: &str) {
            lock(&KNOWN).remove(&self.settings.join(name));
            let _ = std::fs::remove_dir_all(self.copies.join(name));
        }
    }

    fn extension(name: &str) -> &str {
        name.rsplit_once('.').map_or("txt", |(_, e)| e)
    }

    /// The text of the settings file `name` (its real name, whatever profile
    /// is in use), or its newest copy while the file cannot be read.
    pub fn read(name: &str) -> Option<String> {
        match kind_of(name) {
            Some(kind) => Folders::of_the_program().read(name, kind),
            None => crate::app::read_raw(name),
        }
    }

    /// [`read`], with an error for a file that cannot be read now.
    pub fn load(name: &str) -> io::Result<Option<String>> {
        match kind_of(name) {
            Some(kind) => Folders::of_the_program().load(name, kind),
            None => Ok(crate::app::read_raw(name)),
        }
    }

    /// Writes the settings file `name` with `put`; see [`Folders::write`].
    pub fn write(name: &str, text: &str, put: impl FnOnce() -> io::Result<()>) -> io::Result<()> {
        match kind_of(name) {
            Some(kind) => Folders::of_the_program().write(name, kind, text, put),
            None => put(),
        }
    }

    /// Removes the copies of a file: it was deleted, or something was taken
    /// out of it that must not stay in them.
    pub fn forget(name: &str) {
        if kind_of(name).is_some() {
            Folders::of_the_program().forget(name);
        }
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use super::imp::Folders;
    use super::*;

    const FILE: &str = "shortcuts.xml";
    const GOOD: &str = "<NotepadPlus><Macros /></NotepadPlus>";

    fn folders(name: &str) -> Folders {
        let root = std::env::temp_dir().join(format!("nex-good-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("settings")).unwrap();
        Folders {
            settings: root.join("settings"),
            copies: root.join("copies"),
        }
    }

    fn save(f: &Folders, text: &str) -> io::Result<()> {
        let path = f.settings.join(FILE);
        f.write(FILE, Kind::Xml, text, || std::fs::write(path, text))
    }

    #[test]
    fn a_damaged_file_comes_back() {
        let f = folders("damaged");
        save(&f, GOOD).unwrap();
        for damaged in [&b"<NotepadPlus><Mac"[..], b"", b"\0\0\0", b"\xff\xfe<"] {
            std::fs::write(f.settings.join(FILE), damaged).unwrap();
            assert_eq!(f.read(FILE, Kind::Xml).as_deref(), Some(GOOD));
            assert_eq!(
                std::fs::read(f.settings.join(FILE)).unwrap(),
                GOOD.as_bytes()
            );
        }
        // those with something in them are kept
        let kept = std::fs::read_dir(f.copies.join(FILE)).unwrap().flatten();
        let kept = kept.filter(|e| e.file_name().to_string_lossy().starts_with("damaged-"));
        assert_eq!(kept.count(), 2);
    }

    #[test]
    fn a_change_does_not_overwrite_a_damaged_file_unseen() {
        let f = folders("aside");
        std::fs::write(f.settings.join(FILE), "<NotepadPlus><mine").unwrap();
        save(&f, GOOD).unwrap();
        let kept = std::fs::read_dir(f.copies.join(FILE)).unwrap().flatten();
        assert!(kept
            .filter_map(|e| std::fs::read_to_string(e.path()).ok())
            .any(|t| t == "<NotepadPlus><mine"));
    }

    #[test]
    fn a_file_that_cannot_be_read_is_left_alone() {
        let f = folders("unreadable");
        save(&f, GOOD).unwrap();
        // a folder in its place: there, and no file to read
        let path = f.settings.join(FILE);
        std::fs::remove_file(&path).unwrap();
        std::fs::create_dir(&path).unwrap();
        assert_eq!(f.read(FILE, Kind::Xml).as_deref(), Some(GOOD));
        assert!(f
            .write(FILE, Kind::Xml, GOOD, || panic!("written"))
            .is_err());
        // the whole settings folder is away
        std::fs::remove_dir_all(&f.settings).unwrap();
        assert!(f.load(FILE, Kind::Xml).is_err());
    }

    #[test]
    fn a_deleted_file_stays_deleted() {
        let f = folders("deleted");
        save(&f, GOOD).unwrap();
        std::fs::remove_file(f.settings.join(FILE)).unwrap();
        assert_eq!(f.read(FILE, Kind::Xml), None);
    }

    #[test]
    fn old_copies_go() {
        let f = folders("old");
        let dir = f.copies.join(FILE);
        std::fs::create_dir_all(&dir).unwrap();
        for day in 1..=9 {
            std::fs::write(dir.join(format!("2020-01-0{day}.xml")), "<NotepadPlus />").unwrap();
        }
        std::fs::write(dir.join("9999-01-01.xml"), "<NotepadPlus />").unwrap();
        save(&f, GOOD).unwrap();
        let mut left: Vec<String> = std::fs::read_dir(&dir)
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        left.sort();
        assert_eq!(left.len(), 5);
        assert_eq!(left[0], "2020-01-06.xml");
        assert_ne!(left[4], "9999-01-01.xml");
    }

    #[test]
    fn checks() {
        assert!(check("config.xml", "<NotepadPlus>").is_err());
        assert!(check("profiles/0123456789abcdef/config.xml", "").is_err());
        assert!(check("config.xml", GOOD).is_ok());
        // a mistake of the user's, not damage
        assert!(check("settings.json", "{ \"tab_size\": ").is_ok());
        assert!(check("settings.json", "\0\0").is_err());
        assert!(check("workspaces/a.xml", "").is_ok());
        assert!(!fits_xml('\u{1}') && !fits_xml('\u{FFFF}') && fits_xml('\n') && fits_xml('😀'));
    }
}
