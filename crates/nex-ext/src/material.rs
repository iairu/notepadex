//! Material Icon Theme (<https://github.com/material-extensions/vscode-material-icon-theme>,
//! MIT), the built-in icon theme. `tools/gen_material_icons.py` packs it.

use crate::icon_theme::{IconTheme, IconThemeFamily};
use crate::theme::Appearance;
use std::collections::HashMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

/// The icon theme of files and folders until another is chosen.
pub const NAME: &str = "Material Icon Theme";

/// Where its icons are, as far as an [`IconTheme`] knows: a folder that no
/// disk has.
const DIR: &str = "builtin:material-icon-theme";

const INDEX: &[u8] = include_bytes!("../assets/material-icon-theme/index.z");
const ICONS: &[u8] = include_bytes!("../assets/material-icon-theme/icons.z");

fn inflate(packed: &[u8]) -> String {
    let mut out = String::new();
    // (they are in the program: a test reads them)
    let _ = flate2::read::DeflateDecoder::new(packed).read_to_string(&mut out);
    out
}

/// The SVG of one of its icons; None for any other path.
pub fn icon(path: &Path) -> Option<&'static [u8]> {
    static ALL: OnceLock<HashMap<&'static str, &'static str>> = OnceLock::new();
    let name = path.strip_prefix(DIR).ok()?.to_str()?;
    let all = ALL.get_or_init(|| {
        let text: &'static str = Box::leak(inflate(ICONS).into_boxed_str());
        let mut parts = text.split('\0');
        std::iter::from_fn(|| Some((parts.next()?, parts.next()?))).collect()
    });
    all.get(name).map(|svg| svg.as_bytes())
}

/// The theme, as if it were read from an `icon_themes/*.json`.
pub(crate) fn family() -> IconThemeFamily {
    let file = |icon: &str| PathBuf::from(DIR).join(icon);
    let mut theme = IconTheme {
        name: NAME.into(),
        appearance: Some(Appearance::Dark),
        folder: (Some(file("folder")), Some(file("folder-open"))),
        folder_marks: true,
        ..IconTheme::default()
    };
    let (mut stems, mut suffixes) = (HashMap::new(), HashMap::new());
    for line in inflate(INDEX).lines() {
        let mut parts = line.split('\t');
        let (Some(what), Some(value), Some(names)) = (parts.next(), parts.next(), parts.next())
        else {
            continue;
        };
        for name in names.split('|').map(str::to_string) {
            match what {
                "i" => {
                    theme.file_icons.insert(name, file(value));
                }
                "x" => {
                    suffixes.insert(name, value.to_string());
                }
                "n" => {
                    stems.insert(name, value.to_string());
                }
                _ => {
                    let shut = file(&format!("folder-{value}"));
                    let open = file(&format!("folder-{value}-open"));
                    theme.named_folders.insert(name, (Some(shut), Some(open)));
                }
            }
        }
    }
    theme.set_types(stems, suffixes);
    IconThemeFamily {
        name: NAME.into(),
        author: "Material Extensions".into(),
        themes: vec![theme],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files_and_folders_have_their_icons() {
        let t = family().themes.remove(0);
        let name =
            |p: Option<&Path>| p.map(|p| p.file_name().unwrap().to_str().unwrap().to_string());
        let file = |p: &str| name(t.file_icon(Path::new(p)));
        let folder = |p: &str, open| name(t.folder_icon(Path::new(p), open));
        for (path, icon) in [
            ("main.rs", "rust"),
            ("a/b.py", "python"),
            ("README.md", "readme"),
            ("notes.md", "markdown"),
            ("Dockerfile", "docker"),
            ("build.sh", "console"),
            ("CMakePresets.json", "cmake"),
            ("PACKAGE.JSON", "nodejs"),
            (".gitignore", "git"),
        ] {
            assert_eq!(file(path).as_deref(), Some(icon), "{path}");
        }
        assert_eq!(file("thing.unheard"), None);
        for path in ["src", ".src", "_src", "-src", "__src__", "SRC"] {
            assert_eq!(folder(path, false).as_deref(), Some("folder-src"), "{path}");
        }
        assert_eq!(folder("src", true).as_deref(), Some("folder-src-open"));
        assert_eq!(folder("stuff", true).as_deref(), Some("folder-open"));
        assert_eq!(folder("__", false).as_deref(), Some("folder"));
    }

    #[test]
    fn every_icon_is_there() {
        let t = family().themes.remove(0);
        let folders = t.named_folders.values().chain([&t.folder]);
        let folders = folders.flat_map(|(a, b)| [a, b]).flatten();
        let all: Vec<_> = t.file_icons.values().chain(folders).collect();
        assert!(all.len() > 2000, "{}", all.len());
        for path in all {
            let svg = icon(path).unwrap_or_else(|| panic!("{}", path.display()));
            assert!(svg.starts_with(b"<svg"), "{}", path.display());
        }
        assert!(icon(Path::new("/tmp/folder")).is_none());
        assert!(icon(&Path::new(DIR).join("../folder")).is_none());
    }
}
