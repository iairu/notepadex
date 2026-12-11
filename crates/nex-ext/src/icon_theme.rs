//! Icon themes of zedex extensions (`icon_themes/*.json`): file and folder
//! icons, looked up the way zedex's `file_icons` crate does.

use crate::theme::Appearance;
use serde::Deserialize;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Deserialize)]
struct FamilyJson {
    name: String,
    #[serde(default)]
    author: String,
    themes: Vec<ThemeJson>,
}

#[derive(Debug, Clone, Default, Deserialize)]
struct DirectoryIcons {
    collapsed: Option<String>,
    expanded: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
struct IconDefinition {
    path: String,
}

#[derive(Debug, Clone, Deserialize)]
struct ThemeJson {
    name: String,
    #[serde(default)]
    appearance: Option<String>,
    #[serde(default)]
    directory_icons: DirectoryIcons,
    #[serde(default)]
    named_directory_icons: HashMap<String, DirectoryIcons>,
    #[serde(default)]
    chevron_icons: DirectoryIcons,
    #[serde(default)]
    file_stems: HashMap<String, String>,
    #[serde(default)]
    file_suffixes: HashMap<String, String>,
    #[serde(default)]
    file_icons: HashMap<String, IconDefinition>,
}

/// The icon themes of one file.
#[derive(Debug, Clone, PartialEq)]
pub struct IconThemeFamily {
    pub name: String,
    pub author: String,
    pub themes: Vec<IconTheme>,
}

/// One icon theme. Icon paths are absolute.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct IconTheme {
    pub name: String,
    pub appearance: Option<Appearance>,
    pub folder: (Option<PathBuf>, Option<PathBuf>),
    pub named_folders: HashMap<String, (Option<PathBuf>, Option<PathBuf>)>,
    pub chevrons: (Option<PathBuf>, Option<PathBuf>),
    pub file_stems: HashMap<String, String>,
    pub file_suffixes: HashMap<String, String>,
    pub file_icons: HashMap<String, PathBuf>,
}

/// An icon path of the theme, inside the extension `dir`.
fn resolve(dir: &Path, rel: &str) -> Option<PathBuf> {
    use std::path::Component;
    let rel = Path::new(rel.trim_start_matches("./"));
    rel.components()
        .all(|c| matches!(c, Component::Normal(_) | Component::CurDir))
        .then(|| dir.join(rel))
}

impl IconThemeFamily {
    /// Parses an icon theme file of the extension in `dir`.
    pub fn parse(text: &str, dir: &Path) -> Result<IconThemeFamily, String> {
        let f: FamilyJson = serde_json::from_str(text).map_err(|e| e.to_string())?;
        let pair = |d: &DirectoryIcons| {
            (
                d.collapsed.as_deref().and_then(|p| resolve(dir, p)),
                d.expanded.as_deref().and_then(|p| resolve(dir, p)),
            )
        };
        Ok(IconThemeFamily {
            name: f.name,
            author: f.author,
            themes: f
                .themes
                .into_iter()
                .map(|t| IconTheme {
                    name: t.name,
                    appearance: match t.appearance.as_deref() {
                        Some("light") => Some(Appearance::Light),
                        Some("dark") => Some(Appearance::Dark),
                        _ => None,
                    },
                    folder: pair(&t.directory_icons),
                    named_folders: t
                        .named_directory_icons
                        .iter()
                        .map(|(k, v)| (k.clone(), pair(v)))
                        .collect(),
                    chevrons: pair(&t.chevron_icons),
                    file_stems: t.file_stems,
                    file_suffixes: t.file_suffixes,
                    file_icons: t
                        .file_icons
                        .into_iter()
                        .filter_map(|(k, v)| Some((k, resolve(dir, &v.path)?)))
                        .collect(),
                })
                .collect(),
        })
    }
}

impl IconTheme {
    fn icon_for_type(&self, typ: &str) -> Option<&Path> {
        self.file_icons.get(typ).map(PathBuf::as_path)
    }

    /// The icon of a file, as zedex's `FileIcons::get_icon` finds it: the
    /// whole name, then each suffix after a dot, the first part of the
    /// name, the extension, and last the `default` icon.
    pub fn file_icon(&self, path: &Path) -> Option<&Path> {
        let by = |key: &str| {
            self.file_stems
                .get(key)
                .or_else(|| self.file_suffixes.get(key))
                .and_then(|typ| self.icon_for_type(typ))
        };
        if let Some(mut name) = path.file_name().and_then(|n| n.to_str()) {
            if let Some(p) = by(name) {
                return Some(p);
            }
            let mut first_prefix = None;
            while let Some((prefix, suffix)) = name.split_once('.') {
                first_prefix.get_or_insert(prefix);
                if let Some(p) = by(suffix) {
                    return Some(p);
                }
                name = suffix;
            }
            if let Some(p) = first_prefix.filter(|p| !p.is_empty()).and_then(by) {
                return Some(p);
            }
        }
        if let Some(p) = path.extension().and_then(|e| e.to_str()).and_then(by) {
            return Some(p);
        }
        self.icon_for_type("default")
    }

    /// The icon of a folder: its own by name, or the theme's folder icon.
    pub fn folder_icon(&self, path: &Path, expanded: bool) -> Option<&Path> {
        fn pick(pair: &(Option<PathBuf>, Option<PathBuf>), expanded: bool) -> Option<&Path> {
            let (c, e) = pair;
            if expanded {
                e.as_deref().or(c.as_deref())
            } else {
                c.as_deref()
            }
        }
        path.file_name()
            .and_then(|n| n.to_str())
            .and_then(|n| self.named_folders.get(n.trim()))
            .and_then(|p| pick(p, expanded))
            .or_else(|| pick(&self.folder, expanded))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const JSON: &str = r#"{
      "name": "Test Icons", "author": "me",
      "themes": [{
        "name": "Test Icons Dark", "appearance": "dark",
        "directory_icons": {"collapsed": "./icons/folder.svg", "expanded": "./icons/folder-open.svg"},
        "named_directory_icons": {"src": {"collapsed": "./icons/src.svg"}},
        "file_stems": {"Makefile": "make"},
        "file_suffixes": {"rs": "rust", "tar.gz": "archive", "d.ts": "typescript-def"},
        "file_icons": {
          "rust": {"path": "./icons/rust.svg"},
          "make": {"path": "./icons/make.svg"},
          "archive": {"path": "./icons/zip.svg"},
          "typescript-def": {"path": "./icons/dts.svg"},
          "default": {"path": "./icons/file.svg"},
          "evil": {"path": "../../etc/passwd"}
        }
      }]
    }"#;

    #[test]
    fn icons_are_found_like_zedex_finds_them() {
        let dir = Path::new("/ext");
        let f = IconThemeFamily::parse(JSON, dir).unwrap();
        assert_eq!(f.name, "Test Icons");
        let t = &f.themes[0];
        assert_eq!(t.appearance, Some(Appearance::Dark));
        let icon = |p: &str| t.file_icon(Path::new(p)).map(|p| p.to_path_buf());
        assert_eq!(icon("main.rs"), Some(dir.join("icons/rust.svg")));
        assert_eq!(icon("Makefile"), Some(dir.join("icons/make.svg")));
        assert_eq!(icon("a.tar.gz"), Some(dir.join("icons/zip.svg")));
        assert_eq!(icon("x.d.ts"), Some(dir.join("icons/dts.svg")));
        assert_eq!(icon("notes.txt"), Some(dir.join("icons/file.svg")));
        // paths that leave the extension are dropped
        assert!(!t.file_icons.contains_key("evil"));
        assert_eq!(
            t.folder_icon(Path::new("/p/src"), false),
            Some(dir.join("icons/src.svg").as_path())
        );
        assert_eq!(
            t.folder_icon(Path::new("/p/src"), true),
            Some(dir.join("icons/src.svg").as_path())
        );
        assert_eq!(
            t.folder_icon(Path::new("/p/docs"), true),
            Some(dir.join("icons/folder-open.svg").as_path())
        );
    }
}
