//! The file types NotepadEX registers its extensions to on Windows
//! (Preferences > File Association), each with its icon in `notepadex.exe`.
//!
//! The types with an icon of their own are in
//! `docs/brand/file-icons/types.tsv`; `build.rs` embeds their icons. All
//! other extensions share one type, which has the NotepadEX document icon.

const TYPES: &str = include_str!("../../../docs/brand/file-icons/types.tsv");

/// The file type of the extensions without an icon of their own. The other
/// types are `NotepadEX_file.<key>`.
pub const PROG_ID: &str = "NotepadEX_file";

/// The document icon, as `build.rs` numbers it.
pub const DEFAULT_ICON: u16 = 100;

#[derive(Debug, PartialEq)]
pub struct FileType {
    /// Of the icon in notepadex.exe: `notepadex.exe,-<icon>`.
    pub icon: u16,
    key: Option<&'static str>,
    /// What Explorer shows as the type of the file.
    pub name: &'static str,
}

impl FileType {
    pub fn prog_id(&self) -> String {
        match self.key {
            Some(key) => format!("{PROG_ID}.{key}"),
            None => PROG_ID.into(),
        }
    }
}

fn types() -> impl Iterator<Item = (FileType, std::str::Split<'static, char>)> {
    TYPES
        .lines()
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .filter_map(|line| {
            let mut fields = line.split('\t');
            let icon = fields.next()?.parse().ok()?;
            let key = Some(fields.next()?);
            let name = fields.next()?;
            Some((FileType { icon, key, name }, fields.nth(2)?.split(' ')))
        })
}

/// The type of files with the extension `ext` (".rs").
pub fn of(ext: &str) -> FileType {
    types()
        .find(|(_, exts)| exts.clone().any(|e| e.eq_ignore_ascii_case(ext)))
        .map_or(
            FileType {
                icon: DEFAULT_ICON,
                key: None,
                name: "NotepadEX file",
            },
            |(kind, _)| kind,
        )
}

/// Whether a file type in the registry is one of these.
pub fn is_ours(prog_id: &str) -> bool {
    prog_id
        .strip_prefix(PROG_ID)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with('.'))
}

/// Files that run when they are opened, by Windows or by the usual installer
/// of their language. When a program offers to open such a type, Windows can
/// ask which one to use instead of running the file. The installer therefore
/// leaves them out (`RUN` in docs/brand/tools/file_type_icons.js).
#[cfg(any(windows, test))]
const RUN_WHEN_OPENED: [&str; 14] = [
    ".bat", ".cmd", ".vbs", ".js", ".reg", ".ps1", ".py", ".pyw", ".rb", ".pl", ".lua", ".sh",
    ".ahk", ".au3",
];

/// The extensions of [`RUN_WHEN_OPENED`], each with the file type that the
/// installer offered for it up to 0.6.12: (".bat", "NotepadEX.batch").
#[cfg(any(windows, test))]
pub fn no_longer_offered() -> impl Iterator<Item = (&'static str, String)> {
    RUN_WHEN_OPENED.into_iter().filter_map(|ext| {
        let key = of(ext).key?;
        Some((ext, format!("NotepadEX.{key}")))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;
    use std::path::Path;

    #[test]
    fn a_type_for_every_extension() {
        let rust = of(".RS");
        assert_eq!((rust.icon, rust.name), (106, "Rust Source File"));
        assert_eq!(rust.prog_id(), "NotepadEX_file.rust");
        for ext in [".txt", ".nfo", "", ".rsx"] {
            assert_eq!(of(ext).prog_id(), PROG_ID, "{ext}");
            assert_eq!(of(ext).icon, DEFAULT_ICON, "{ext}");
        }
        assert!(is_ours(&rust.prog_id()) && is_ours(PROG_ID));
        assert!(!is_ours("NotepadEX.md") && !is_ours("NotepadEX_files"));
    }

    /// .bat and .cmd files stopped running where NotepadEX was installed.
    #[test]
    fn scripts_stay_with_what_runs_them() {
        let all: Vec<_> = no_longer_offered().collect();
        assert_eq!(all.len(), RUN_WHEN_OPENED.len());
        for ext in [".bat", ".cmd"] {
            assert!(all.contains(&(ext, "NotepadEX.batch".into())), "{ext}");
        }
        assert!(all.contains(&(".vbs", "NotepadEX.vb".into())));
    }

    /// The list, the pictures, the installer and the Mac's Info.plist agree
    /// (docs/brand/tools/file_type_icons.js was run after a change).
    #[test]
    fn the_list_is_everywhere() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let read = |file: &str| std::fs::read_to_string(root.join(file)).unwrap();
        let installer = read("installer/FileTypes.wxs");
        let mac = read("packaging/macos/Info.plist");
        let (mut ids, mut keys, mut seen) = (HashSet::new(), HashSet::new(), HashSet::new());
        let lines = TYPES
            .lines()
            .filter(|l| !l.is_empty() && !l.starts_with('#'))
            .count();
        assert_eq!(types().count(), lines);
        for (kind, exts) in types() {
            let key = kind.key.unwrap();
            assert!(kind.icon > DEFAULT_ICON && ids.insert(kind.icon), "{key}");
            assert!(keys.insert(key), "{key}");
            for file in [
                format!("docs/brand/file-icons/{key}.ico"),
                format!("docs/brand/file-icons/{key}.svg"),
                format!("packaging/macos/file-icons/{key}.icns"),
            ] {
                assert!(root.join(&file).exists(), "{file}");
            }
            let class = format!("Key=\"Software\\Classes\\NotepadEX.{key}\"");
            assert!(installer.contains(&class), "{class}");
            let icon = format!("Value=\"[#NotepadExExe],-{}\"", kind.icon);
            assert!(installer.contains(&icon), "{icon}");
            assert!(mac.contains(&format!("<string>{key}</string>")), "{key}");
            for ext in exts {
                assert!(ext.starts_with('.') && seen.insert(ext), "{ext}");
                // the installer has .md in NotepadEX.wxs
                let offered = format!("Key=\"Software\\Classes\\{ext}\\OpenWithProgids\"");
                let wanted = ext != ".md" && !RUN_WHEN_OPENED.contains(&ext);
                assert_eq!(installer.contains(&offered), wanted, "{ext}");
                let listed = format!("Name=\"{ext}\" Value=\"NotepadEX.{key}\"");
                assert_eq!(installer.contains(&listed), wanted, "{ext}");
                let bare = &ext[1..];
                assert!(mac.contains(&format!("<string>{bare}</string>")), "{ext}");
            }
        }
    }
}
